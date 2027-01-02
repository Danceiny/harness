//! Compare matched inputs. Cost is paid even for work that never qualifies.
use super::capabilities::{Inventory, Version};
use super::{cost, Arm, Delivery, Stratum};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize)]
struct UnitCost {
    interventions: Option<f64>,
    human_minutes: Option<f64>,
    wait_minutes: Option<f64>,
    input_tokens: Option<f64>,
    output_tokens: Option<f64>,
    cost_usd: Option<f64>,
}

fn ratio(value: f64, count: usize) -> Option<f64> {
    (count != 0).then(|| value / count as f64)
}

// A change in which particular requests fail is invisible in cohort totals.
#[derive(Serialize, PartialEq)]
struct Quality {
    qualified: Option<bool>,
    reworked: Option<bool>,
    rejected: bool,
}

impl Quality {
    fn worse_than(&self, before: &Self) -> bool {
        (before.qualified == Some(true) && self.qualified != Some(true))
            || (self.reworked == Some(true) && before.reworked != Some(true))
            || (self.rejected && !before.rejected)
    }
}

#[derive(Serialize)]
pub(super) struct Group {
    #[serde(flatten)]
    stratum: Stratum,
    arm: Arm,
    deliveries: Vec<String>,
    cases: BTreeMap<String, Quality>,
    #[serde(flatten)]
    inventory: Inventory,
    n: usize,
    qualified: usize,
    reworked: usize,
    unknown: usize,
    rework_unknown: usize,
    incomplete: usize,
    lost_followup: usize,
    rejected: usize,
    adopted: usize,
    severe_miss: usize,
    unauthorized: usize,
    qualified_rate: Option<f64>,
    rework_rate: Option<f64>,
    median_elapsed_minutes: Option<f64>,
    elapsed_samples: usize,
    total: cost::Summary,
    per_qualified: UnitCost,
    reasons: Vec<&'static str>,
}

fn display(value: Option<f64>) -> String {
    value.map_or_else(|| "unknown".to_string(), |v| format!("{v:.2}"))
}

impl Group {
    fn new(stratum: &Stratum, arm: Arm, rows: &[&Delivery]) -> Result<Self, String> {
        let n = rows.len();
        let count =
            |f: fn(&super::outcome::Summary) -> bool| rows.iter().filter(|d| f(&d.outcome)).count();
        let qualified = count(|o| o.qualified == Some(true));
        let unknown = count(|o| o.qualified.is_none());
        let reworked = count(|o| o.reworked == Some(true));
        let rework_unknown = count(|o| o.reworked.is_none());
        let total = cost::summarize(rows.iter().flat_map(|r| r.attempts.iter().map(|a| &a.cost)))?;
        let unit = |v: Option<f64>| v.and_then(|num| ratio(num, qualified));
        let per_qualified = UnitCost {
            interventions: unit(total.interventions.map(|v| v as f64)),
            human_minutes: unit(total.human_minutes),
            wait_minutes: unit(total.wait_minutes),
            input_tokens: unit(total.input_tokens.map(|v| v as f64)),
            output_tokens: unit(total.output_tokens.map(|v| v as f64)),
            cost_usd: unit(total.cost_usd),
        };
        let mut elapsed: Vec<_> = rows.iter().filter_map(|d| d.elapsed_minutes).collect();
        elapsed.sort_by(f64::total_cmp);
        let len = elapsed.len();
        let median_elapsed_minutes =
            (len > 0).then(|| (elapsed[(len - 1) / 2] + elapsed[len / 2]) / 2.);
        let mut reasons = vec![];
        if rows.iter().any(|d| {
            d.attempts
                .iter()
                .any(|a| a.status == super::Status::Running)
        }) {
            reasons.push("open_attempt");
        }
        if qualified == 0 {
            reasons.push("no_qualified");
        }
        if unknown > 0 {
            reasons.push("unknown_outcome");
        }
        if total.human_minutes.is_none() {
            reasons.push("missing_human_minutes");
        }
        Ok(Self {
            stratum: stratum.clone(),
            arm,
            inventory: Inventory::new(rows),
            deliveries: rows.iter().map(|d| d.id.clone()).collect(),
            cases: rows
                .iter()
                .filter_map(|d| {
                    Some((
                        d.case.clone()?,
                        Quality {
                            qualified: d.outcome.qualified,
                            reworked: d.outcome.reworked,
                            rejected: d.outcome.rejected,
                        },
                    ))
                })
                .collect(),
            n,
            qualified,
            reworked,
            unknown,
            rework_unknown,
            incomplete: count(|o| !o.window_complete),
            lost_followup: count(|o| o.lost_followup),
            rejected: count(|o| o.rejected),
            adopted: count(|o| o.adopted),
            severe_miss: count(|o| o.severe_miss),
            unauthorized: count(|o| o.unauthorized),
            qualified_rate: ratio(qualified as f64, n - unknown),
            rework_rate: ratio(reworked as f64, n - rework_unknown),
            median_elapsed_minutes,
            elapsed_samples: len,
            total,
            per_qualified,
            reasons,
        })
    }

    pub(super) fn line(&self) -> String {
        format!("{} / {} / {} {:?}: n={} qualified={} unknown={} reworked={} rework-unknown={} capabilities-unknown={}{} median={} min; per qualified: {} human min, {} wait min, {} input / {} output tokens, USD {} {}",
            self.stratum.kind,self.stratum.complexity,self.stratum.model,self.arm,self.n,self.qualified,
            self.unknown,self.reworked,self.rework_unknown,self.inventory.capabilities_unknown,self.inventory.line(),display(self.median_elapsed_minutes),
            display(self.per_qualified.human_minutes),display(self.per_qualified.wait_minutes),
            display(self.per_qualified.input_tokens),display(self.per_qualified.output_tokens),
            display(self.per_qualified.cost_usd),self.reasons.join(", "))
    }
}

#[derive(Serialize)]
pub(super) struct Comparison {
    #[serde(flatten)]
    stratum: Stratum,
    verdict: &'static str,
    intervention: Option<BTreeSet<Version>>,
    reasons: BTreeSet<&'static str>,
    saved_human_minutes: Option<f64>,
    repeat_difference: Option<f64>,
}
impl Comparison {
    pub(super) fn line(&self) -> String {
        format!(
            "{} / {} / {}: {} {}",
            self.stratum.kind,
            self.stratum.complexity,
            self.stratum.model,
            self.verdict,
            self.reasons.iter().copied().collect::<Vec<_>>().join(", ")
        )
    }
}

fn compare(stratum: &Stratum, groups: &[Group], incomplete: bool) -> Comparison {
    let mut reasons = BTreeSet::new();
    if incomplete {
        reasons.insert("unlinked_facts");
    }
    for (value, reason) in [
        (&stratum.model, "unknown_model"),
        (&stratum.kind, "unknown_kind"),
        (&stratum.complexity, "unknown_complexity"),
    ] {
        if ["unknown", "unspecified", "unrated", "?"]
            .iter()
            .any(|label| value.eq_ignore_ascii_case(label))
        {
            reasons.insert(reason);
        }
    }
    let find = |arm| {
        groups
            .iter()
            .find(|g| g.stratum == *stratum && g.arm == arm)
    };
    let (base, repeat, candidate) = (find(Arm::Baseline), find(Arm::Repeat), find(Arm::Candidate));
    for (arm, reason) in [
        (Arm::Baseline, "missing_baseline"),
        (Arm::Repeat, "missing_repeat"),
        (Arm::Candidate, "missing_candidate"),
    ] {
        if find(arm).is_none() {
            reasons.insert(reason);
            if groups.iter().any(|g| {
                g.arm == arm
                    && g.stratum.kind == stratum.kind
                    && g.stratum.complexity == stratum.complexity
                    && g.stratum.model != stratum.model
            }) {
                reasons.insert("model_mismatch");
            }
        }
    }
    for g in [base, repeat, candidate].into_iter().flatten() {
        reasons.extend(g.reasons.iter().copied());
        if g.n < crate::record::MIN_CLOSED_TASKS {
            reasons.insert("small_sample");
        }
        if g.cases.len() != g.n || base.is_some_and(|b| b.cases.keys().ne(g.cases.keys())) {
            reasons.insert("unmatched_cases");
        }
        if g.inventory.capabilities_unknown > 0 {
            reasons.insert("missing_capability_inventory");
        }
        if g.incomplete > 0 {
            reasons.insert("incomplete_window");
        }
        if g.rework_unknown > 0 || g.lost_followup > 0 {
            reasons.insert("incomplete_followup");
        }
        if g.severe_miss > 0 {
            reasons.insert("severe_miss");
        }
        if g.unauthorized > 0 {
            reasons.insert("unauthorized");
        }
    }
    let mut intervention = None;
    let mut saved_human_minutes = None;
    let mut repeat_difference = None;
    let mut verdict = "inconclusive";
    if let (Some(b), Some(r), Some(c)) = (base, repeat, candidate) {
        if !reasons.contains("unmatched_cases") && !reasons.contains("missing_capability_inventory")
        {
            match b.inventory.intervention(&r.inventory, &c.inventory) {
                Ok(added) => intervention = Some(added),
                Err(reason) => {
                    reasons.insert(reason);
                }
            }
        }
        if b.cases.iter().any(|(case, before)| {
            c.cases
                .get(case)
                .is_some_and(|after| after.worse_than(before))
        }) {
            reasons.insert("quality_regression");
        }
        if b.cases.keys().eq(r.cases.keys()) && b.cases != r.cases {
            reasons.insert("unstable_baseline");
        }
        if reasons.is_empty() {
            if let (Some(x), Some(y), Some(z)) = (
                b.per_qualified.human_minutes,
                r.per_qualified.human_minutes,
                c.per_qualified.human_minutes,
            ) {
                let saved = x - z;
                let noise = (x - y).abs();
                saved_human_minutes = Some(saved);
                repeat_difference = Some(noise);
                if saved.abs() <= noise + f64::EPSILON * x.max(y).max(z) * 4. {
                    reasons.insert("within_repeat_variation");
                } else if saved > 0. {
                    verdict = "lower_human_minutes";
                } else {
                    verdict = "higher_human_minutes";
                }
            }
        }
    }
    Comparison {
        stratum: stratum.clone(),
        verdict,
        intervention,
        reasons,
        saved_human_minutes,
        repeat_difference,
    }
}

pub(super) fn summarize(
    rows: &[Delivery],
    incomplete: &BTreeSet<Stratum>,
) -> Result<(Vec<Group>, Vec<Comparison>), String> {
    let mut cells = BTreeMap::<(&Stratum, Arm), Vec<&Delivery>>::new();
    for row in rows {
        cells.entry((&row.stratum, row.arm)).or_default().push(row);
    }
    let mut groups = vec![];
    for ((stratum, arm), cell) in &cells {
        groups.push(Group::new(stratum, *arm, cell)?);
    }
    let strata: BTreeSet<_> = cells.keys().map(|(s, _)| *s).collect();
    let comparisons = strata
        .into_iter()
        .map(|s| compare(s, &groups, incomplete.contains(s)))
        .collect();
    Ok((groups, comparisons))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deliveries::report;
    use serde_json::{json, Value};

    // Each arm runs the same three inputs, but never shares calls or decisions.
    fn matched(candidate_minutes: u32) -> Value {
        let mut rows = Vec::new();
        for (arm, minutes) in [
            ("baseline", 10),
            ("repeat", 11),
            ("candidate", candidate_minutes),
        ] {
            for case in ["one", "two", "three"] {
                let id = format!("{arm}-{case}");
                let start = if arm == "candidate" {
                    "2026-12-20T09:45:00Z"
                } else {
                    "2026-12-20T09:00:00Z"
                };
                let capabilities = if arm == "candidate" {
                    json!([{"id":"review","version":"v2","evidence":format!("use-{id}")}])
                } else {
                    json!([])
                };
                rows.push(json!({
                    "id":id, "link":format!("ticket-{id}"),"case":case,"arm":arm,
                    "kind":"bug","complexity":"S","model":"m1",
                    "attempts":[{"id":id,"project":"store","task":id,"status":"merged",
                        "capabilities":capabilities,"started_at":start,"ended_at":"2026-12-20T10:00:00Z","evidence":"merge",
                        "cost":{"decisions":[{"id":id,"human_minutes":minutes,"wait_minutes":0,"evidence":"time"}],"usage":[]}}],
                    "events":[
                        {"id":format!("receipt-{id}"),"at":"2026-12-20T10:00:00Z","kind":"delivered","evidence":"receipt"},
                        {"id":format!("ok-{id}"),"at":"2026-12-20T10:00:00Z","kind":"accepted","source":"recipient","evidence":"acceptance"}]
                }));
            }
        }
        json!({"window_days":7,"as_of":"2026-12-28T12:00:00Z","deliveries":rows})
    }
    fn run(input: Value) -> Vec<Comparison> {
        report(serde_json::from_value(input).unwrap())
            .unwrap()
            .comparisons
    }
    #[test]
    fn only_claim_a_measured_change_above_repeat_variation() {
        let result = run(matched(7));
        assert_eq!(result[0].verdict, "lower_human_minutes");
        assert_eq!(result[0].repeat_difference, Some(1.));
        assert_eq!(result[0].saved_human_minutes, Some(3.));
        assert!(run(matched(9))[0]
            .reasons
            .contains("within_repeat_variation"));
        assert_eq!(run(matched(12))[0].verdict, "higher_human_minutes");
    }

    #[test]
    fn only_recorded_versioned_use_counts_and_only_once_per_delivery() {
        let mut input = matched(1);
        let attempt = &mut input["deliveries"][6]["attempts"][0];
        let used = attempt["capabilities"][0].clone();
        attempt["capabilities"] = json!([used, used]);
        let mut retry = attempt.clone();
        retry["id"] = json!("retry");
        input["deliveries"][6]["attempts"]
            .as_array_mut()
            .unwrap()
            .push(retry);
        let report = report(serde_json::from_value(input).unwrap()).unwrap();
        assert!(report.groups[2].line().contains("review@v2=3"));
        let value = serde_json::to_value(report).unwrap();
        let candidate = &value["groups"][2];
        assert_eq!(candidate["capabilities_unknown"], 0);
        assert_eq!(
            candidate["capabilities"],
            json!([{
                "id":"review","version":"v2","deliveries":["candidate-one","candidate-three","candidate-two"]
            }])
        );
        assert_eq!(
            value["comparisons"][0]["intervention"],
            json!([{"id":"review","version":"v2"}])
        );
        assert_eq!(value["comparisons"][0]["saved_human_minutes"], 9.0);
    }

    #[test]
    fn missing_inventory_or_a_changed_control_cannot_credit_a_tool() {
        for (i, inventory, reason) in [
            (0, Value::Null, "missing_capability_inventory"),
            (
                3,
                json!([{"id":"review","version":"v1","evidence":"E-control"}]),
                "unstable_baseline_capabilities",
            ),
            (6, json!([]), "missing_intervention"),
            (
                6,
                json!([{"id":"review","version":"v3","evidence":"E-version"}]),
                "inconsistent_intervention",
            ),
        ] {
            let mut input = matched(1);
            input["deliveries"][i]["attempts"][0]["capabilities"] = inventory;
            let r = &run(input)[0];
            assert_eq!(r.verdict, "inconclusive");
            assert!(r.reasons.contains(reason), "{:?}", r.reasons);
            assert!(r.intervention.is_none() && r.saved_human_minutes.is_none());
        }

        let mut input = matched(1);
        let mut repair = input["deliveries"][6]["attempts"][0].clone();
        repair["id"] = json!("repair");
        repair.as_object_mut().unwrap().remove("capabilities");
        input["deliveries"][6]["attempts"]
            .as_array_mut()
            .unwrap()
            .push(repair);
        let r = report(serde_json::from_value(input).unwrap()).unwrap();
        assert_eq!(r.groups[2].inventory.capabilities_unknown, 1);
        assert_eq!(r.comparisons[0].verdict, "inconclusive");
    }

    #[test]
    fn a_consistent_upgrade_may_replace_a_version_but_not_an_unrelated_tool() {
        let mut input = matched(1);
        for i in 0..6 {
            input["deliveries"][i]["attempts"][0]["capabilities"] =
                json!([{"id":"review","version":"v1","evidence":format!("prior-{i}")}]);
        }
        assert_eq!(run(input.clone())[0].verdict, "lower_human_minutes");
        for i in 0..6 {
            input["deliveries"][i]["attempts"][0]["capabilities"][0]["id"] = json!("different");
        }
        assert!(run(input)[0]
            .reasons
            .contains("unrelated_capability_removed"));
    }

    #[test]
    fn reject_ci_placeholders_and_double_spent_receipts() {
        for (key, value) in [
            ("version", "unknown"),
            ("evidence", " "),
            (
                "evidence",
                "https://github.com/org/project/actions/runs/123",
            ),
            ("evidence", "use-candidate-two"),
        ] {
            let mut input = matched(1);
            input["deliveries"][6]["attempts"][0]["capabilities"][0][key] = json!(value);
            assert!(report(serde_json::from_value(input).unwrap()).is_err());
        }
    }

    #[test]
    fn unrated_cases_cannot_be_matched_by_absence_of_a_rating() {
        let mut input = matched(1);
        for row in input["deliveries"].as_array_mut().unwrap() {
            row["complexity"] = json!("unrated");
        }
        let result = run(input);
        assert!(result[0].reasons.contains("unknown_complexity"));
        assert!(result[0].saved_human_minutes.is_none());
    }
    #[test]
    fn faster_does_not_excuse_a_miss_or_lost_followup() {
        for (event, reason) in [
            ("severe_miss", "severe_miss"),
            ("unauthorized", "unauthorized"),
            ("reopened", "quality_regression"),
            ("lost_followup", "incomplete_followup"),
        ] {
            let mut input = matched(1);
            input["deliveries"][6]["events"].as_array_mut().unwrap().push(json!({
                "id":"incident","kind":event,"at":"2026-12-27T10:00:00Z","evidence":"incident-record"
            }));
            let c = &run(input)[0];
            assert_eq!(c.verdict, "inconclusive");
            assert!(c.reasons.contains(reason));
            assert_eq!(c.saved_human_minutes, None);
        }
    }
    #[test]
    fn no_comparison_across_models_samples_or_incomplete_costs() {
        let mut input = matched(1);
        input["deliveries"][6]["case"] = json!("four");
        assert!(run(input)[0].reasons.contains("unmatched_cases"));
        let mut input = matched(1);
        input["deliveries"][6]["attempts"][0]["cost"]["decisions"][0]["human_minutes"] =
            Value::Null;
        assert!(run(input)[0].reasons.contains("missing_human_minutes"));
        let mut input = matched(1);
        for i in 6..9 {
            input["deliveries"][i]["model"] = json!("m2");
        }
        let results = run(input);
        assert_eq!(results.len(), 2);
        assert!(results
            .iter()
            .all(|r| r.reasons.contains("model_mismatch") && r.verdict == "inconclusive"));
        let mut input = matched(1);
        input["deliveries"].as_array_mut().unwrap().drain(3..6);
        assert!(run(input)[0].reasons.contains("missing_repeat"));
    }

    #[test]
    fn the_same_number_of_failures_can_conceal_a_new_failure() {
        for (indices, reason) in [
            ([0, 4, 6], "unstable_baseline"),
            ([0, 3, 7], "quality_regression"),
        ] {
            let mut input = matched(1);
            for i in indices {
                input["deliveries"][i]["events"].as_array_mut().unwrap().push(json!({
                    "id":format!("rework-{i}"),"kind":"reopened","at":"2026-12-21T10:00:00Z","evidence":"review"
                }));
            }
            let c = &run(input)[0];
            assert!(c.reasons.contains(reason));
            assert_eq!(c.verdict, "inconclusive");
        }
    }

    #[test]
    fn open_attempts_or_unlinked_facts_can_hide_cost_or_harm() {
        let mut input = matched(1);
        let mut extra = input["deliveries"][6].clone();
        extra["link"] = Value::Null;
        extra["attempts"] = json!([]);
        extra["events"] = json!([{"id":"miss","at":"2026-12-21T10:00:00Z","kind":"severe_miss","evidence":"check"}]);
        input["deliveries"].as_array_mut().unwrap().push(extra);
        let c = &run(input)[0];
        assert!(c.reasons.contains("unlinked_facts"));
        assert_eq!(c.verdict, "inconclusive");

        let mut input = matched(1);
        let repair = json!({"id":"repair","task":"repair","project":"store","status":"running","started_at":"2026-12-27T09:00:00Z",
             "evidence":"repair","cost":{"usage":[],"decisions":[]}});
        input["deliveries"][6]["attempts"]
            .as_array_mut()
            .unwrap()
            .push(repair);
        let c = &run(input)[0];
        assert!(c.reasons.contains("open_attempt"));
        assert_eq!(c.verdict, "inconclusive");
    }
}
