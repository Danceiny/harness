//! Local, advisory only. Rebuild from retained answers so withdrawal and
//! retention take effect without a second copy of the authorization ledger.
mod attention;
mod chains;
mod independence;
mod merge;
pub(crate) mod preflight;
pub(crate) mod shadow;
use super::evaluation::Rule;
use crate::{auth, interrogate, levels::Layer, paths::Project, tasks, util};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn field<'a>(r: &'a Value, key: &str) -> &'a str {
    r[key].as_str().unwrap_or_default()
}

// Reconsideration changes permission, not the first answer to the question.
fn first(r: &Value) -> &Value {
    r.get("prior_denial").unwrap_or(r)
}
fn implicit_denial(row: &Value) -> bool {
    let r = first(row);
    r["state"] == "denied" && r["via"] == "tty" && r["implicit_denial"] == true
}
// Preserve the historical denominator, but old keyboard records cannot
// establish that a person explicitly chose no in the validation period.
fn legacy_tty_denial(c: &Case<'_>) -> bool {
    let r = first(c.row);
    !c.yes && r["via"] == "tty" && !r["implicit_denial"].is_boolean()
}
fn label(row: &Value) -> Option<bool> {
    let r = first(row);
    if row.get("prior_denial").is_some() && r["state"] != "denied" {
        return None;
    }
    match field(r, "via") {
        "" | "asker" => return None,
        _ => {}
    }
    match field(r, "state") {
        "used" | "approved" | "expired" => Some(true),
        "denied" if !implicit_denial(row) => Some(false),
        _ => None,
    }
}

struct Case<'a> {
    row: &'a Value,
    // Copies of one contract settle together but can link several tasks.
    sibling_tasks: Vec<&'a str>,
    opened: util::Moment,
    answered: util::Moment,
    yes: bool,
}

fn cases(rows: &[Value], now: util::Moment) -> Vec<Case<'_>> {
    let mut out: Vec<Case<'_>> = Vec::new();
    for row in rows {
        let (Some(yes), Ok(opened), Ok(answered)) = (
            label(row),
            util::parse_iso(field(row, "created")),
            util::parse_iso(field(first(row), "decided")),
        ) else {
            continue;
        };
        if answered < opened || answered > now {
            continue;
        }
        // One answer can settle several copies of the same contract.
        if let Some(prior) = out
            .iter_mut()
            .find(|p| p.answered == answered && p.yes == yes && auth::same_question(p.row, row))
        {
            prior.opened = prior.opened.min(opened);
            prior.sibling_tasks.push(field(row, "task"));
        } else {
            out.push(Case {
                row,
                sibling_tasks: Vec::new(),
                opened,
                answered,
                yes,
            });
        }
    }
    out.sort_by_key(|c| c.answered);
    out
}

#[derive(Default)]
struct Votes {
    yes: usize,
    no: usize,
}
impl Votes {
    fn vote(&mut self, yes: bool) {
        if yes {
            self.yes += 1
        } else {
            self.no += 1
        }
    }
    fn unanimous(&self) -> Option<bool> {
        match (self.yes, self.no) {
            (0, 0) => None,
            (_, 0) => Some(true),
            (0, _) => Some(false),
            _ => None,
        }
    }
}

// Similarity is for finding counterexamples only. A stripped fingerprint
// can never serve as a grant or as proof two operations are identical.
fn family(scope: &str) -> &str {
    scope.split_once('#').map_or(scope, |(s, _)| s)
}
#[derive(Default)]
struct History {
    exact: Votes,
    related: Votes,
    scenario: Votes,
}
impl History {
    // A refusal in the same family challenges an optimistic exact match.
    // Broader inference requires independent support, never an authority.
    fn predict(&self) -> Option<bool> {
        if self.related.no > 0 {
            return self.related.unanimous();
        }
        if self.exact.yes > 0 || self.related.yes >= 2 {
            return Some(true);
        }
        if self.scenario.yes + self.scenario.no >= 3 {
            return self.scenario.unanimous();
        }
        None
    }
}
fn missing_context(project: &str, scenario: &str, scope: &str) -> bool {
    matches!(project.trim(), "" | auth::NO_PROJECT)
        || scenario.trim().is_empty()
        || scope.trim().is_empty()
}

// A retry can change the live review. Only replay can read this projection.
// Copy just the changed records and never infer a checkout identifier.
fn at_opening(row: &Value) -> Option<std::borrow::Cow<'_, Value>> {
    let Some(review) = row.get("opening_review") else {
        return Some(std::borrow::Cow::Borrowed(row));
    };
    let mut first = row.clone();
    first["origin"] = json!(review["origin"].as_str()?);
    first["level"] = json!(review["level"].as_str()?);
    if !review["has_checkout"].as_bool()? {
        first.as_object_mut()?.remove("checkout");
    }
    if review["frozen"].as_bool()? {
        first["freeze"] = json!(true);
    } else {
        first.as_object_mut()?.remove("freeze");
    }
    Some(std::borrow::Cow::Owned(first))
}

fn history(
    cases: &[Case<'_>],
    at: util::Moment,
    project: &str,
    scenario: &str,
    scope: &str,
) -> History {
    let mut h = History::default();
    if missing_context(project, scenario, scope) {
        return h;
    }
    for c in cases.iter().take_while(|c| c.answered < at) {
        if field(c.row, "project") != project
            || field(c.row, "scenario") != scenario
            || field(c.row, "scope").trim().is_empty()
        {
            continue;
        }
        h.scenario.vote(c.yes);
        let other = field(c.row, "scope");
        if family(other) == family(scope) {
            h.related.vote(c.yes);
            if other == scope {
                h.exact.vote(c.yes)
            }
        }
    }
    h
}

#[derive(Default, Serialize)]
struct Causes {
    unseen: usize,
    missing_context: usize,
    sparse: usize,
    conflict: usize,
}

impl Causes {
    fn observe(&mut self, row: &Value, history: &History) {
        if missing_context(
            field(row, "project"),
            field(row, "scenario"),
            field(row, "scope"),
        ) {
            self.missing_context += 1;
        } else if history.scenario.yes + history.scenario.no == 0 {
            self.unseen += 1;
        } else if history.scenario.yes > 0 && history.scenario.no > 0 {
            self.conflict += 1;
        } else {
            self.sparse += 1;
        }
    }
}

#[derive(Default, Serialize)]
struct Score {
    correct: usize,
    wrong: usize,
    abstained: usize,
    false_positive: usize,
}
impl Score {
    fn observe(&mut self, prediction: Option<bool>, yes: bool) {
        match prediction {
            None => self.abstained += 1,
            Some(p) if p == yes => self.correct += 1,
            Some(p) => {
                self.wrong += 1;
                self.false_positive += usize::from(p);
            }
        }
    }
}
// Replay only the channel policy. Old rows do not capture the task budget,
// task layer or whether a second prompt actually reached a human.
#[derive(Default, Serialize)]
struct Routing {
    delivery_unknown: usize,
    notified: usize,
    eligible: usize,
    answered_in_window: usize,
    late: usize,
    no_known_answer: usize,
}
fn routing(rows: &[Value], now: util::Moment) -> Routing {
    let mut counts = Routing::default();
    for row in rows {
        let Some(delivered) = row["notified"].as_bool() else {
            counts.delivery_unknown += 1;
            continue;
        };
        if !delivered {
            continue;
        }
        counts.notified += 1;
        let Ok(at) = util::parse_iso(field(row, "created")) else {
            continue;
        };
        if at > now {
            continue;
        }
        let Some(mut pending) = at_opening(row) else {
            continue;
        };
        pending.to_mut()["state"] = json!(auth::PENDING);
        let Some(seconds) = grace(rows, &pending, at) else {
            continue;
        };
        counts.eligible += 1;
        match util::parse_iso(field(first(row), "decided")) {
            Ok(end) if end >= at && end <= now && label(row).is_some() => {
                if end - at <= chrono::Duration::seconds(seconds) {
                    counts.answered_in_window += 1
                } else {
                    counts.late += 1
                }
            }
            _ => counts.no_known_answer += 1,
        }
    }
    counts
}

fn replay(rows: &[Value], now: util::Moment) -> Value {
    let data = cases(rows, now);
    let mut exact = Score::default();
    let mut related = Score::default();
    let mut majority = Score::default();
    let mut baseline = Score::default();
    let mut states = BTreeMap::new();
    let mut adaptive = Score::default();
    let mut pilot = merge::Pilot::new(&data);
    let mut forecasts = vec![None; data.len()];
    let mut causes = Causes::default();
    let mut frozen = Score::default();
    let mut validation_denied = 0;
    let mut validation_legacy = 0;
    let mut cold = 0;
    let mut starts: Vec<_> = data.iter().map(|c| c.opened).collect();
    starts.sort_unstable();
    // Split by opening time, never by answer order. All ties stay together.
    let cutoff = starts.get(starts.len() * 4 / 5).copied();

    let mut invalid = 0;
    let mut unknown = 0;
    let mut timed = 0;
    for row in rows {
        if label(row).is_none() {
            unknown += 1;
            continue;
        }
        match (
            util::parse_iso(field(row, "created")),
            util::parse_iso(field(first(row), "decided")),
        ) {
            (Ok(a), Ok(b)) if a <= b && b <= now => timed += 1,
            _ => invalid += 1,
        }
    }
    let duplicates = timed - data.len();
    for row in rows {
        let state = match field(row, "state") {
            name @ ("approved" | "denied" | "pending" | "expired" | "used" | "withdrawn"
            | "needs-plan" | "unconfirmed") => name,
            _ => "other",
        };
        *states.entry(state).or_insert(0usize) += 1;
    }
    for (index, c) in data.iter().enumerate() {
        let h = history(
            &data,
            c.opened,
            field(c.row, "project"),
            field(c.row, "scenario"),
            field(c.row, "scope"),
        );
        if h.scenario.yes + h.scenario.no == 0 {
            cold += 1
        }
        let prediction = h.predict();
        if prediction.is_none() {
            causes.observe(c.row, &h);
        }
        adaptive.observe(prediction, c.yes);
        pilot.observe(&data, index, c.opened, &h, false);
        if let Some(split) = cutoff.filter(|t| c.opened >= *t) {
            let prior = history(
                &data,
                split,
                field(c.row, "project"),
                field(c.row, "scenario"),
                field(c.row, "scope"),
            );
            frozen.observe(prior.predict(), c.yes);
            forecasts[index] = pilot.observe(&data, index, split, &prior, true);
            validation_denied += usize::from(!c.yes);
            validation_legacy += usize::from(legacy_tty_denial(c));
        }
        exact.observe(h.exact.unanimous(), c.yes);
        related.observe(h.related.unanimous(), c.yes);
        let votes = h.scenario;
        majority.observe(
            (votes.yes != votes.no).then_some(votes.yes > votes.no),
            c.yes,
        );
        baseline.observe(Some(true), c.yes);
    }
    let denied = data.iter().filter(|c| !c.yes).count();
    let tested = frozen.correct + frozen.wrong + frozen.abstained;
    let both_classes = validation_denied > validation_legacy && validation_denied < tested;
    let validation = independence::report(&data, cutoff, &forecasts);
    let hypothesis = pilot.report(data.len(), tested, both_classes);
    // Keep the history-only benchmark unchanged. A structural candidate
    // must clear the full denominator AND the independent frozen test.
    let candidate_met =
        hypothesis["target_met"] == true && validation["eligible_for_target"] == true;
    json!({"schema":"harness.auth.replay/v1","total":rows.len(),"states":states,"labeled":data.len(),
        "unscored_or_duplicate":rows.len()-data.len(),"denied":denied,
        "once":data.iter().filter(|c| first(c.row)["once"]==true).count(),
        "correct":exact.correct,"wrong":exact.wrong,"abstained":exact.abstained,
        "exact":exact,"family":related,"scenario_majority":majority,"always_yes_baseline":baseline,
        "reconsidered":rows.iter().filter(|r|r.get("prior_denial").is_some()).count(),
        "unknown":unknown,"invalid_timing":invalid,"duplicate_rows":duplicates,
        "implicit_denials":rows.iter().filter(|r|implicit_denial(r)).count(),
        "legacy_tty_denials":data.iter().filter(|c|legacy_tty_denial(c)).count(),
        "cold_start":cold,"adaptive":adaptive,
        "abstention_causes":causes,
        "merge_hypothesis":hypothesis,
        "decision_validation":{"independence":validation,"target_met":candidate_met},
        "holdout":{"start":cutoff.map(util::iso),"total":tested,"denied":validation_denied,"adaptive":frozen},
        "routing_estimate":routing(rows,now),
        "preflight_estimate":preflight::estimate(rows,now),
        "full_history_perfect":!data.is_empty() && adaptive.correct==data.len(),
        "target_met": both_classes && frozen.correct==tested && adaptive.wrong==0 && adaptive.abstained==0,
        "holdout_perfect_with_both_classes":both_classes && frozen.correct==tested,
        "interruptions_saved":Value::Null})
}

// Count distinct instructions that really reached the agent output path.
// The journal is append-only, so a retry must not count as another person
// spared. Restrict the join to requests still retained by this project.
fn observed(rows: &[Value], events: &[Value], now: util::Moment) -> Value {
    let index: BTreeMap<_, _> = rows.iter().map(|r| (field(r, "id"), r)).collect();
    let mut first_wait = BTreeMap::new();
    for e in events {
        if e["kind"] != "auth.prompt_deferred" {
            continue;
        }
        let id = field(e, "request");
        let Some(row) = index.get(id) else { continue };
        let (Ok(opened), Ok(at), Some(span)) = (
            util::parse_iso(field(row, "created")),
            util::parse_iso(field(e, "ts")),
            e["wait_seconds"].as_i64(),
        ) else {
            continue;
        };
        if id.is_empty() || at < opened || at > now || !(1..=900).contains(&span) {
            continue;
        }
        first_wait
            .entry(id)
            .and_modify(|prior: &mut (util::Moment, i64)| *prior = (*prior).min((at, span)))
            .or_insert((at, span));
    }
    let mut within = 0;
    let mut late = 0;
    let mut unresolved = 0;
    let mut ambiguous = 0;
    for (id, (at, span)) in &first_wait {
        let row = index[id];
        match util::parse_iso(field(first(row), "decided")) {
            Ok(answer) if label(row).is_some() && answer <= now => {
                if answer <= *at {
                    ambiguous += 1
                } else if answer - *at <= chrono::Duration::seconds(*span) {
                    within += 1
                } else {
                    late += 1
                }
            }
            _ => unresolved += 1,
        }
    }
    json!({"deferred_requests":first_wait.len(),"answered_in_window":within,"late":late,
        "unresolved":unresolved,"ambiguous_order":ambiguous})
}

// A policy stop happens before filing, so it may have neither a project
// nor a request. Keep these events separate from all answer denominators.
fn policy_blocks(events: &[Value], now: util::Moment) -> (Value, Value, Value) {
    let (mut guard, mut push, mut other) = (0usize, 0usize, 0usize);
    let (mut human, mut protected) = (0usize, 0usize);
    let mut sessions = BTreeMap::<&str, BTreeMap<&str, Vec<util::Moment>>>::new();
    let mut ungrouped = 0usize;
    for event in events {
        if event["kind"] != "auth.deny" {
            continue;
        }
        let Some(at) = util::parse_iso(field(event, "ts"))
            .ok()
            .filter(|t| *t <= now)
        else {
            continue;
        };
        let session = field(event, "session").trim();
        let rule = field(event, "rule").trim();
        if [session, rule].iter().any(|s| {
            matches!(*s, "" | "-" | "?" | "00000000-0000-0000-0000-000000000000")
                || ["unknown", "none", "null", "n/a"]
                    .iter()
                    .any(|x| s.eq_ignore_ascii_case(x))
        }) {
            ungrouped += 1;
        } else {
            sessions
                .entry(session)
                .or_default()
                .entry(rule)
                .or_default()
                .push(at);
        }
        match field(event, "rule") {
            "self-approval" => {
                guard += 1;
                // Never try to reconstruct the guard from a truncated
                // command or interpret a stop as a person's decision.
                match field(event, "guard") {
                    "human_decision" => human += 1,
                    "other" => protected += 1,
                    _ => {}
                }
            }
            "shared-change.protected-push" => push += 1,
            _ => other += 1,
        }
    }
    // A session can repeat more than one rule. Count it once, but only
    // compare adjacent stops on the same rule, including same-second stops.
    let (mut repeated, mut repeats, mut short, mut minute) = (0usize, 0usize, 0usize, 0usize);
    for rules in sessions.values_mut() {
        repeated += usize::from(rules.values().any(|times| times.len() > 1));
        for times in rules.values_mut() {
            times.sort_unstable();
            for pair in times.windows(2) {
                let gap = pair[1] - pair[0];
                repeats += 1;
                short += usize::from(gap <= chrono::Duration::seconds(10));
                minute += usize::from(gap <= chrono::Duration::seconds(60));
            }
        }
    }
    (
        json!({"events":guard+push+other,"self_approval_guard":guard,"protected_push":push,"other":other}),
        json!({"human_decision":human,"other":protected,"unclassified":guard-human-protected}),
        json!({"sessions":sessions.len(),"repeated_sessions":repeated,"repeat_events":repeats,
            "within_10s":short,"within_60s":minute,"ungrouped":ungrouped}),
    )
}

// Request counts, including sibling checkouts. An overrun only marks the
// end of a task's wait budget. It can precede either approval or expiry.
fn wait_outcomes(rows: &[Value], now: util::Moment) -> (Value, Value, Value) {
    let (mut approved, mut unanswered, mut unknown) = (0usize, 0usize, 0usize);
    let (mut waits, mut later, mut used, mut tied, mut invalid) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    let (mut withdrawn, mut expired, mut denied, mut pending, mut other) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    for row in rows {
        let mark = field(row, "overtime");
        if mark.is_empty() && row["state"] != "expired" {
            continue;
        }
        let opened = util::parse_iso(field(row, "created")).ok();
        let end = util::parse_iso(field(row, "decided")).ok();
        let ordered = opened.zip(end).is_some_and(|(a, b)| a <= b && b <= now);
        let has_yes = matches!(field(row, "state"), "approved" | "used" | "expired")
            && !matches!(field(row, "via"), "" | "asker")
            && ordered;
        let no_answer = ordered
            && field(row, "via").is_empty()
            && field(row, "by").is_empty()
            && row.get("prior_denial").is_none();
        if row["state"] == "expired" {
            if has_yes {
                approved += 1;
            } else if no_answer {
                unanswered += 1;
            } else {
                unknown += 1;
            }
        }
        if mark.is_empty() {
            continue;
        }
        let Some(at) = util::parse_iso(mark)
            .ok()
            .filter(|t| opened.is_some_and(|a| a <= *t && *t <= now))
        else {
            invalid += 1;
            continue;
        };
        if row["state"] != auth::PENDING && (!ordered || end.is_some_and(|t| t < at)) {
            invalid += 1;
            continue;
        }
        waits += 1;
        // Count one final outcome per wait. A reconsidered approval still
        // resolves the wait, even if first() supplies a no for training.
        if end == Some(at) {
            tied += 1;
        } else if has_yes {
            later += 1;
            used += usize::from(row["state"] == "used");
        } else {
            match field(row, "state") {
                "withdrawn" => withdrawn += 1,
                "expired" if no_answer => expired += 1,
                "denied" if auth::explicit_denial(row) => denied += 1,
                auth::PENDING => pending += 1,
                _ => other += 1,
            }
        }
    }
    (
        json!({"after_approval":approved,"without_answer_evidence":unanswered,"unknown":unknown}),
        json!({"requests":waits,"approved_later":later,"used_after_approval":used,"ambiguous_order":tied,"invalid_timing":invalid}),
        json!({"approved_later":later,"withdrawn":withdrawn,"expired_without_answer":expired,
            "explicit_denial":denied,"pending":pending,"ambiguous_order":tied,"other":other}),
    )
}

#[cfg(test)]
mod stops;

pub(crate) fn report(project: &Project, everywhere: bool) -> util::Result<Value> {
    if !super::permits_local_recall(project) {
        crate::bail!("Local distillation is unavailable or paused.")
    }
    let rows = auth::requests((!everywhere).then_some(project), &[])?;
    let now = util::now();
    let mut result = replay(&rows, now);
    let mut kinds = vec!["auth.prompt_deferred", "auth.request", "notify"];
    if everywhere {
        kinds.push("auth.deny");
    }
    let events = crate::journal::tail(usize::MAX, &kinds, "");
    let (blocks, guards, repeats) = if everywhere {
        policy_blocks(&events, now)
    } else {
        (Value::Null, Value::Null, Value::Null)
    };
    result["policy_blocks"] = blocks;
    result["self_approval_details"] = guards;
    result["policy_repeats"] = repeats;
    let (expirations, over_budget, outcomes) = wait_outcomes(&rows, now);
    result["expirations"] = expirations;
    result["over_budget"] = over_budget;
    result["over_budget_outcomes"] = outcomes;
    result["operation_chains"] = chains::report(&rows, now);
    result["shadow"] = shadow::report(&rows, &events, now);
    result["notification_events"] = attention::report(&rows, &events, now);
    result["observed_routing"] = observed(&rows, &events, now);
    result["observed_preflight"] = preflight::observations(project, everywhere, &rows, now);
    Ok(result)
}

// The same review requirement drives live routing and the filing-time
// observation. Never reconstruct an earlier review from today's task.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum Review {
    Unbound,
    Unknown,
    Standard,
    High,
}

fn review_at_filing(project: &Project, task_id: &str) -> Review {
    let task = if task_id.is_empty() {
        tasks::focused_in(&project.root)
    } else if task_id.starts_with("T-") && !task_id.contains(['/', '\\']) {
        tasks::load(task_id).ok()
    } else {
        return Review::Unknown;
    };
    let Some(task) = task else {
        return if task_id.is_empty() {
            Review::Unbound
        } else {
            Review::Unknown
        };
    };
    if interrogate::required_for(Some(project), &task)
        || !matches!(
            Layer::parse(&task.layer),
            Ok(Layer::Entry | Layer::Task | Layer::Module)
        )
    {
        Review::High
    } else {
        Review::Standard
    }
}

fn high_bar(project: &Project, task_id: &str) -> bool {
    matches!(
        review_at_filing(project, task_id),
        Review::High | Review::Unknown
    )
}

pub(crate) fn advice(
    project: &Project,
    scenario: &str,
    scope: &str,
    task_id: &str,
    command: &str,
    fingerprint: &str,
    check: Option<&auth::Decision>,
) -> Option<String> {
    if !super::permits_local_recall(project) {
        return None;
    }
    let now = util::now();
    let rows = auth::requests(Some(project), &[]).ok()?;
    // A default stop is not a preference. It must not make the remaining
    // positive examples look unanimous to the live advice path either.
    let unconfirmed_stop = rows.iter().any(|row| {
        let answer = first(row);
        answer["state"] == "denied"
            && !auth::explicit_denial(answer)
            && row["scenario"] == scenario
            && family(field(row, "scope")) == family(scope)
    });
    let key = auth::project_key(Some(project));
    let mut answers = cases(&rows, now);
    // Preserve old terminal rows in historical metrics only. Live advice
    // must not attribute an unconfirmed terminal stop to the human.
    answers.retain(|c| c.yes || auth::explicit_denial(first(c.row)));
    let h = history(&answers, now, &key, scenario, scope);
    let high = high_bar(project, task_id);
    if h.related.no > 0 {
        return Some("A similar request was refused. Check what changed before asking again. Prior decisions give no permission.".into());
    }
    if unconfirmed_stop {
        return None;
    }
    if high && h.related.yes > 0 {
        return Some("High-bar review: challenge the earlier example against the current target and rollback plan. A fresh decision is still required.".into());
    }
    // Only an agent's read-only check can fall back to a structural clue.
    // Share this one ledger read and keep actual answer evidence first.
    let exact_advice = || {
        // A family is useful for finding a refusal, but it can contain unrelated
        // commands. Fingerprints also collapse whitespace inside quoted arguments.
        // The ledger's 2000-character truncation can trim spaces before the ellipsis.
        if h.exact.yes == 0
            || fingerprint.is_empty()
            || command.trim().is_empty()
            || command.ends_with('…')
            || command.chars().count() >= 2000
        {
            return None;
        }
        let checkout = crate::paths::checkout(&project.root);
        let mut exact = answers.iter().rev().filter(|c| {
            c.yes
                && c.answered < now
                && c.row["project"] == key
                && !checkout.is_empty()
                && c.row["checkout"] == checkout
                && c.row["scenario"] == scenario
                && c.row["scope"] == scope
                && c.row["command"] == command
                && c.row["fingerprint"] == fingerprint
        });
        let last = exact.next()?;
        if last.row["state"] == "expired" {
            return Some("The earlier approval for this exact command expired. Check the actual result before asking again. Do not retry with that receipt.".into());
        }
        // Keep the two-answer threshold for repeated questions. This advice
        // never enters the permission check.
        let check = Rule::CheckCoverage.decide(false, exact.next().is_some(), false);
        (check == "check").then(|| "Repeated question. Check the existing receipt and actual result before prompting again. Prior answers give no permission.".into())
    };
    exact_advice().or_else(|| {
        if high {
            return None;
        }
        shadow::probe::advice(&rows, now.timestamp(), check?, command).map(str::to_owned)
    })
}

fn may_wait(request: &Value) -> bool {
    request["state"] == auth::PENDING
        && !auth::red(request)
        && request.get("freeze").is_none()
        && auth::remote_of(request).is_empty()
        && request["origin"] != "native"
}

// Preserve the original channel on first contact, after a refusal, on a
// missed latest delivery, or when there is no time left to wait.
fn grace(rows: &[Value], request: &Value, now: util::Moment) -> Option<i64> {
    if request["notified"] != true
        || !may_wait(request)
        || missing_context(
            field(request, "project"),
            field(request, "scenario"),
            field(request, "scope"),
        )
    {
        return None;
    }
    let start = util::parse_iso(field(request, "created")).ok()?;
    const LIMIT: i64 = 15 * 60;
    if now < start || (now - start).num_seconds() >= LIMIT {
        return None;
    }
    // Require a successful latest response and a majority in the last three
    // resolved deliveries. A refusal or channel switch invalidates precedent.
    // A solitary old timeout is recoverable after a successful response.
    let mut outcomes = BTreeMap::new();
    let mut last_refusal = None;
    for row in rows {
        if !["project", "scenario"]
            .iter()
            .all(|k| !field(request, k).is_empty() && request[k] == row[k])
        {
            continue;
        }
        let Some(answered) = util::parse_iso(field(first(row), "decided"))
            .ok()
            .filter(|t| *t < start && start - *t <= chrono::Duration::days(7))
        else {
            continue;
        };
        if row["state"] == "withdrawn" && row.get("prior_denial").is_none() {
            continue;
        }
        let opened = util::parse_iso(field(row, "created")).ok()?;
        if answered < opened {
            return None;
        }
        if first(row)["state"] == "denied" {
            last_refusal = Some(last_refusal.map_or(answered, |t: util::Moment| t.max(answered)));
        }
        // A refusal is relevant even when the notification failed or the
        // human replied through another interface. Only delivered requests
        // of this origin can establish a response-time precedent.
        if row["notified"] != true
            || field(row, "scope").trim().is_empty()
            || field(request, "origin").is_empty()
            || row["origin"] != request["origin"]
        {
            continue;
        }
        let via = field(first(row), "via");
        // A Codex form is opened by the agent. Its reply is not evidence
        // that the notification alone could have reached the human.
        let outcome =
            (label(row) == Some(true) && via.starts_with("channel:") && via != "channel:codex")
                .then_some((via, (answered - opened).num_seconds()));
        // A single answer may cover several checkouts. Keep a tied negative.
        outcomes
            .entry(answered)
            .and_modify(|prior: &mut Option<(&str, i64)>| {
                if *prior != outcome {
                    *prior = None
                }
            })
            .or_insert(outcome);
    }
    let mut last = outcomes
        .iter()
        .rev()
        .take(3)
        .take_while(|(time, _)| last_refusal.is_none_or(|denied| **time > denied))
        .map(|(_, outcome)| *outcome);
    let (channel, a) = last.next()??;
    let (previous, b) = last.flatten().next()?;
    if channel != previous {
        return None;
    }
    let remaining = (a.max(b) + 10).clamp(15, LIMIT) - (now - start).num_seconds();
    (remaining > 0).then_some(remaining)
}

// An integer is the original first-offer format. A recovery can only
// coalesce a short burst, never reopen the initial 90-second window.
const FIRST_OFFER: i64 = 90;
const RECOVERY: i64 = 5;

fn offer_window(value: &Value) -> Option<(i64, i64)> {
    if let Some(first) = value.as_i64() {
        return Some((first, FIRST_OFFER));
    }
    Some((value.get("recovery")?.as_i64()?, RECOVERY))
}

// Suggesting a channel does not prove a person saw it. Serialize the
// first suggestion with receipt writes, and let normal guidance recover if
// its presenter disappeared. Neither a retry nor a new session buys more time.
fn repeat_offer(project: &Project, request: &Value, budget: i64, terminal: bool) -> Option<String> {
    match field(request, "origin") {
        "declared" | "tripwire" => {}
        "contract" if !terminal => {}
        _ => return None,
    }
    let id = field(request, "id");
    let path = crate::paths::auth_state();
    let guard = util::locked(&path, util::LOCK_TIMEOUT).ok()?;
    let current = auth::get_request(id).ok()?;
    if [
        "id",
        "state",
        "project",
        "checkout",
        "task",
        "scenario",
        "scope",
        "origin",
        "created",
        "fingerprint",
        "level",
        "freeze",
        "remote",
    ]
    .iter()
    .any(|&key| current.get(key) != request.get(key))
    {
        return Some(format!("The request changed. Check `harness auth show {id}`. Do not prompt or proceed on this stale result."));
    }
    let now = util::now();
    let opened = util::parse_iso(field(&current, "created")).ok()?;
    if now < opened {
        return None;
    }
    // Keep the complete displayed snapshot intact. This private cache is
    // written only under the auth lock and contains no request text or IDs.
    let cache = crate::paths::home().join("approval-forms.json");
    let mut offers = util::read_json_or(&cache, json!({})).ok()?;
    let map = offers.as_object_mut()?;
    // Preserve existing form keys. A terminal suggestion cannot suppress
    // the first interactive offer for this receipt, or vice versa.
    let prefix = if terminal { "terminal|" } else { "" };
    let key = util::digest(&format!("{prefix}{id}|{opened}"), 64);
    let stamp = now.timestamp();
    let mut seconds = 0;
    if let Some(value) = map.get(&key) {
        let (at, window) = offer_window(value)?;
        if at < opened.timestamp() || at > stamp {
            return None;
        }
        seconds = (window - (stamp - at)).min(budget);
    }
    if seconds <= 0 {
        map.retain(|_, v| {
            offer_window(v).is_some_and(|(at, window)| at <= stamp && at > stamp - window)
        });
        if map.len() < 256 {
            // Another request can evict an expired entry. In that case
            // the request age still prevents a second long wait.
            let offer = if (now - opened).num_seconds() >= FIRST_OFFER {
                json!({"recovery":stamp})
            } else {
                json!(stamp)
            };
            map.insert(key, offer);
            util::write_json(&cache, &offers, util::PRIVATE_MODE).ok()?;
        }
        return None;
    }
    drop(guard);
    let (event, channel) = if terminal {
        ("auth.terminal_repeat", "A terminal reply")
    } else {
        ("auth.form_repeat", "A form")
    };
    crate::journal::log(
        event,
        Some(project),
        vec![("request", json!(id)), ("wait_seconds", json!(seconds))],
    );
    Some(format!("{channel} was already suggested. Do not prompt again. Continue independent work. Check `harness auth wait {id} --timeout {seconds}s`. Respect cancellation. Never proceed without approval."))
}

pub(crate) fn quiet_wait(project: &Project, request: &Value) -> Option<String> {
    quiet_wait_for(
        project,
        request,
        std::env::var_os("CODEX_THREAD_ID").is_some(),
    )
}

pub(crate) fn quiet_wait_for(project: &Project, request: &Value, codex: bool) -> Option<String> {
    static ID: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^R-[0-9]{8}-[0-9a-f]{6}$").unwrap());
    if !ID.is_match(field(request, "id"))
        || !may_wait(request)
        || request["project"] != auth::project_key(Some(project))
        || high_bar(project, field(request, "task"))
        || !super::permits_local_recall(project)
    {
        return None;
    }
    let budget = crate::waits::left(Some(project), request)
        .ok()?
        .num_seconds();
    if budget <= 0 {
        return None;
    }
    let rows = auth::requests(Some(project), &[]).ok()?;
    // A driven prompt cannot carry a human reply, but a separate
    // registered presenter can still show the first Codex form.
    let terminal = crate::hooks::chat_unavailable().is_some()
        && !(codex && crate::hooks::chat_approval_enabled());
    let Some(remaining) = grace(&rows, request, util::now()) else {
        return repeat_offer(project, request, budget, terminal);
    };
    let remaining = remaining.min(budget);
    let id = field(request, "id");
    // Count a deferred instruction, never a saved human interruption. The
    // request ID lets retro deduplicate retries and join the eventual reply.
    crate::journal::log(
        "auth.prompt_deferred",
        Some(project),
        vec![("request", json!(id)), ("wait_seconds", json!(remaining))],
    );
    let fallback = if !terminal {
        "use the registered form once"
    } else {
        "offer the human the terminal option once"
    };
    Some(format!("The notification channel accepted this request. Avoid a second prompt. Continue independent work. Check the receipt with `harness auth wait {id} --timeout {remaining}s`. If still pending afterwards, {fallback}. Never proceed without approval."))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn question(second: i64) -> Value {
        let start =
            util::parse_iso("2026-12-01T12:00:00Z").unwrap() + chrono::Duration::seconds(second);
        json!({"project":"demo","scenario":"publish","scope":"docs#x","origin":"declared","notified":true,
       "created":util::iso(start),"decided":util::iso(start+chrono::Duration::seconds(20)),"via":"channel:desktop","state":"used","once":true})
    }
    #[test]
    fn grace_is_bounded_and_requires_delivery_and_independent_examples() {
        let mut r = question(120);
        r["state"] = json!("pending");
        let now = util::parse_iso(field(&r, "created")).unwrap();
        let mut past = vec![question(0), question(60)];
        assert_eq!(grace(&past, &r, now), Some(30));
        assert_eq!(grace(&past, &r, now + chrono::Duration::seconds(30)), None);
        assert_eq!(grace(&past[..1], &r, now), None);
        assert_eq!(grace(&[question(0), question(0)], &r, now), None);
        for (k, v) in [
            ("notified", json!(false)),
            ("level", json!("red")),
            ("project", json!("other")),
            ("freeze", json!({})),
        ] {
            let mut changed = r.clone();
            changed[k] = v;
            assert_eq!(grace(&past, &changed, now), None);
        }
        let mut sequence = past.clone();
        sequence.push(question(120));
        let audit = routing(&sequence, now + chrono::Duration::seconds(30));
        assert_eq!((audit.eligible, audit.answered_in_window), (1, 1));
        past[1]["via"] = json!("channel:other");
        assert_eq!(grace(&past, &r, now), None);
        past[1]["via"] = json!("channel:desktop");
        let mut missed = past.clone();
        missed[1]["state"] = json!("expired");
        missed[1]["via"] = json!("");
        assert_eq!(grace(&missed, &r, now), None);
        past[1]["state"] = json!("denied");
        assert_eq!(grace(&past, &r, now), None);
        past[1]["via"] = json!("tty");
        past[1]["implicit_denial"] = json!(true);
        assert_eq!(label(&past[1]), None);
        assert_eq!(grace(&past, &r, now), None);
    }
    #[test]
    fn a_codex_form_does_not_predict_an_external_notification_reply() {
        let mut r = question(120);
        r["state"] = json!("pending");
        let now = util::parse_iso(field(&r, "created")).unwrap();
        let mut past = [question(0), question(60)];
        for row in &mut past {
            row["via"] = json!("channel:codex");
        }
        assert_eq!(grace(&past, &r, now), None);
    }

    #[test]
    fn channel_recovers_after_one_miss_but_not_after_a_refusal() {
        let mut r = question(240);
        r["state"] = json!("pending");
        let now = util::parse_iso(field(&r, "created")).unwrap();
        let mut past = vec![question(0), question(60), question(120)];
        past[1]["state"] = json!("expired");
        past[1]["via"] = json!("");
        assert_eq!(grace(&past, &r, now), Some(30));
        past[1]["state"] = json!("denied");
        past[1]["via"] = json!("tty");
        assert_eq!(grace(&past, &r, now), None);
        past[1]["notified"] = json!(false);
        assert_eq!(grace(&past, &r, now), None);
        past[1]["origin"] = json!("tripwire");
        assert_eq!(grace(&past, &r, now), None);
    }

    #[test]
    fn terminal_retries_do_not_hide_the_first_form_or_change_the_receipt() {
        use crate::{config, paths, testutil::Home};
        let mut home = Home::new("approval-terminal-");
        home.set_more("HARNESS_DISTILL", "on");
        home.set_more("HARNESS_NOW", "2026-12-01T12:00:00Z");
        home.set_more("HARNESS_DRIVEN", "1");
        home.set_more("CLAUDE_CODE_ENTRYPOINT", "");
        config::forget();
        let project = Project::new(home.dir.path().join("repo"));
        std::fs::create_dir_all(project.dir()).unwrap();
        std::fs::write(
            project.config_path(),
            config::project_toml("demo", "Demo", "true", "", ""),
        )
        .unwrap();
        let id = "R-20261201-abcdef";
        let row = json!({"id":id,"project":auth::project_key(Some(&project)),"scenario":"shared-change",
            "scope":"docs","origin":"declared","created":util::iso(util::now()),"state":"pending"});
        util::write_json(
            &paths::auth_state(),
            &json!({"requests":{id:row}}),
            util::PRIVATE_MODE,
        )
        .unwrap();
        let mut contract = row.clone();
        contract["origin"] = json!("contract");
        assert!(repeat_offer(&project, &contract, 30, true).is_none());
        let counts =
            || preflight::observations(&project, false, std::slice::from_ref(&row), util::now());
        assert!(quiet_wait_for(&project, &row, false).is_none());
        for _ in 0..2 {
            let repeat = repeat_offer(&project, &row, 12, true).unwrap();
            assert!(repeat.contains("--timeout 12s") && repeat.contains("terminal"));
            assert!(!repeat.contains("auth approve") && !repeat.contains("form"));
        }
        assert_eq!(counts()["requests_with_repeat_terminal_held"], 1);
        assert_eq!(counts()["requests_with_repeat_form_held"], 0);
        home.set_more("HARNESS_DRIVEN", "");
        home.set_more("HARNESS_NOW", "2026-12-01T12:00:01Z");
        assert!(quiet_wait_for(&project, &row, false).is_none());
        assert!(quiet_wait_for(&project, &row, false)
            .unwrap()
            .contains("A form"));
        assert_eq!(counts()["requests_with_repeat_form_held"], 1);
        home.set_more("HARNESS_DRIVEN", "1");
        assert!(quiet_wait_for(&project, &row, false)
            .unwrap()
            .contains("--timeout 89s"));
        home.set_more("HARNESS_NOW", "2026-12-01T12:01:30Z");
        assert!(quiet_wait_for(&project, &row, false).is_none());
        assert!(quiet_wait_for(&project, &row, false)
            .unwrap()
            .contains("--timeout 5s"));
        assert_eq!(auth::get_request(id).unwrap(), row);
    }

    #[test]
    fn a_retry_checks_the_receipt_without_renewing_the_first_offer() {
        use crate::{config, paths, testutil::Home};
        let mut home = Home::new("approval-offer-");
        home.set_more("HARNESS_DISTILL", "on");
        home.set_more("HARNESS_NOW", "2026-12-01T12:00:00Z");
        config::forget();
        let project = Project::new(home.dir.path().join("repo"));
        std::fs::create_dir_all(project.dir()).unwrap();
        std::fs::write(
            project.config_path(),
            config::project_toml("demo", "Demo", "true", "", ""),
        )
        .unwrap();
        let id = "R-20261201-abcdef";
        let r = json!({"id":id, "project":auth::project_key(Some(&project)), "scenario":"shared-change",
            "scope":"docs", "origin":"tripwire", "created":util::iso(util::now()), "state":"pending", "notified":false});
        let save = |row: &Value| {
            util::write_json(
                &paths::auth_state(),
                &json!({"requests":{id:row}}),
                util::PRIVATE_MODE,
            )
            .unwrap();
        };
        for (key, value) in [
            ("level", json!("red")),
            ("origin", json!("native")),
            ("remote", json!("host")),
            ("freeze", json!({})),
            ("task", json!("T-unknown")),
            ("state", json!("needs-plan")),
        ] {
            let mut changed = r.clone();
            changed[key] = value;
            save(&changed);
            assert!(quiet_wait(&project, &changed).is_none());
            assert_eq!(auth::get_request(id).unwrap(), changed);
        }
        save(&r);
        home.set_more("HARNESS_DISTILL", "off");
        assert!(quiet_wait(&project, &r).is_none());
        assert_eq!(auth::get_request(id).unwrap(), r);
        home.set_more("HARNESS_DISTILL", "on");
        assert!(quiet_wait(&project, &r).is_none());
        let repeat = quiet_wait(&project, &r).unwrap();
        assert!(
            repeat.contains("auth wait R-20261201-abcdef --timeout 90s"),
            "{repeat}"
        );
        assert!(!repeat.contains("approve ") && !repeat.contains("present_request"));
        home.set_more("HARNESS_NOW", "2026-12-01T12:01:29Z");
        assert!(quiet_wait(&project, &r).unwrap().contains("--timeout 1s"));
        home.set_more("HARNESS_NOW", "2026-12-01T12:01:30Z");
        assert!(quiet_wait(&project, &r).is_none());
        assert!(quiet_wait(&project, &r).unwrap().contains("--timeout 5s"));
        home.set_more("HARNESS_NOW", "2026-12-01T12:01:31Z");
        assert!(quiet_wait(&project, &r).unwrap().contains("--timeout 4s"));
        assert!(repeat_offer(&project, &r, 2, false)
            .unwrap()
            .contains("--timeout 2s"));
        home.set_more("HARNESS_NOW", "2026-12-01T12:01:35Z");
        assert!(quiet_wait(&project, &r).is_none());
        assert!(quiet_wait(&project, &r).unwrap().contains("--timeout 5s"));
        util::write_json(
            &paths::home().join("approval-forms.json"),
            &json!({}),
            util::PRIVATE_MODE,
        )
        .unwrap();
        assert!(quiet_wait(&project, &r).is_none());
        assert!(quiet_wait(&project, &r).unwrap().contains("--timeout 5s"));
        let mut saved = auth::get_request(id).unwrap();
        let cache = std::fs::read_to_string(paths::home().join("approval-forms.json")).unwrap();
        assert!(!cache.contains(id));
        assert_eq!(saved, r);
        for state in ["approved", "denied", "used", "withdrawn"] {
            saved["state"] = json!(state);
            save(&saved);
            let stale = quiet_wait(&project, &r).unwrap();
            assert!(
                stale.contains("auth show") && !stale.contains("approve "),
                "{stale}"
            );
            assert_eq!(auth::get_request(id).unwrap(), saved);
        }
    }

    #[test]
    fn observed_deferrals_are_scoped_and_retries_do_not_extend_the_original_window() {
        let mut row = question(0);
        row["id"] = json!("one");
        let event = |id: &str, t| json!({"kind":"auth.prompt_deferred","request":id,"ts":question(t)["created"],"wait_seconds":10});
        let events = [event("one", 15), event("one", 1), event("other", 1)];
        let now = util::parse_iso("2026-12-02T00:00:00Z").unwrap();
        let counts = observed(&[row.clone()], &events, now);
        assert_eq!(counts["deferred_requests"], 1);
        assert_eq!(counts["late"], 1);
        assert_eq!(counts["answered_in_window"], 0);
        assert_eq!(
            observed(&[row.clone()], &events[..1], now)["answered_in_window"],
            1
        );
        row["state"] = json!("pending");
        assert_eq!(observed(&[row], &events, now)["unresolved"], 1);
    }

    #[test]
    fn frozen_two_class_replay_counts_both_cold_starts_and_entire_holdout() {
        let rows: Vec<_> = (0..10)
            .map(|index| {
                let mut r = question(index * 60);
                if index % 2 == 1 {
                    r["scope"] = json!("private#y");
                    r["state"] = json!("denied");
                }
                r
            })
            .collect();
        let report = replay(&rows, util::parse_iso("2026-12-02T00:00:00Z").unwrap());
        assert_eq!(report["cold_start"], 1);
        assert_eq!(report["adaptive"]["abstained"], 2);
        assert_eq!(report["adaptive"]["correct"], 8);
        assert_eq!(report["holdout"]["total"], 2);
        assert_eq!(report["holdout"]["denied"], 1);
        assert_eq!(report["holdout_perfect_with_both_classes"], true);
        let mut ambiguous = rows.clone();
        ambiguous[9]["via"] = json!("tty");
        let now = util::parse_iso("2026-12-02T00:00:00Z").unwrap();
        assert_eq!(
            replay(&ambiguous, now)["holdout_perfect_with_both_classes"],
            false
        );
        ambiguous[9]["implicit_denial"] = json!(false);
        assert_eq!(
            replay(&ambiguous, now)["holdout_perfect_with_both_classes"],
            true
        );
        assert_eq!(report["full_history_perfect"], false);
        assert_eq!(report["always_yes_baseline"]["false_positive"], 5);
    }

    #[test]
    fn approval_missing_context_is_never_a_shared_history() {
        let now = util::parse_iso("2026-12-02T00:00:00Z").unwrap();
        for (key, empty) in [
            ("project", "-"),
            ("project", "  "),
            ("project", ""),
            ("scenario", " "),
            ("scope", " "),
        ] {
            let mut rows = [question(0), question(60)];
            for row in &mut rows {
                row[key] = json!(empty);
            }
            rows[1]["state"] = json!("denied");
            let report = replay(&rows, now);
            assert_eq!(report["labeled"], 2);
            assert_eq!(report["abstention_causes"]["missing_context"], 2);
            assert_eq!(report["adaptive"]["abstained"], 2);
            assert_eq!(report["merge_hypothesis"]["rolling"]["false_positive"], 0);
            assert_eq!(
                report["merge_hypothesis"]["rolling_audit"]["missing_context"],
                2
            );
            let mut third = question(120);
            third[key] = json!(empty);
            third["state"] = json!("pending");
            rows[1]["state"] = json!("used");
            assert_eq!(
                grace(
                    &rows,
                    &third,
                    util::parse_iso(field(&third, "created")).unwrap()
                ),
                None
            );
        }
        let mut rows = [question(0), question(60), question(120), question(180)];
        for row in &mut rows[..3] {
            row["scope"] = json!("");
        }
        assert_eq!(replay(&rows, now)["adaptive"]["abstained"], 4);
    }

    #[test]
    fn reconsideration_preserves_original_negative_and_time() {
        let mut first = question(0);
        first["prior_denial"] = json!({"via":"tty","decided":first["decided"],"state":"denied"});
        first["decided"] = question(120)["decided"].clone();
        let report = replay(
            &[first, question(60)],
            util::parse_iso("2026-12-02T00:00:00Z").unwrap(),
        );
        assert_eq!(report["denied"], 1);
        assert_eq!(report["reconsidered"], 1);
        assert_eq!(report["exact"]["wrong"], 1);
        assert_eq!(report["exact"]["false_positive"], 0);
    }
    #[test]
    fn one_answer_across_checkouts_and_a_refusal_challenges_a_family() {
        let mut shared = question(0);
        shared["origin"] = json!("contract");
        let mut refusal = question(60);
        refusal["state"] = json!("denied");
        refusal["scope"] = json!("docs#y");
        let now = util::parse_iso("2026-12-02T00:00:00Z").unwrap();
        let report = replay(&[shared.clone(), shared, refusal, question(120)], now);
        assert_eq!(report["duplicate_rows"], 1);
        assert_eq!(report["adaptive"]["abstained"], 3);
        assert_eq!(report["holdout"]["total"], 1);
        assert_eq!(report["target_met"], false);
    }
}
