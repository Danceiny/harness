//! Pure replay of a frozen decision rule. The verifier owns the labels and
//! external observations. Neither reaches the rule, which cannot call a tool.
use crate::util;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Rule {
    Proceed,
    CheckCoverage,
    CheckMaterialCoverage,
    AlwaysAsk,
}

impl Rule {
    pub(super) fn decide(
        self,
        complete: bool,
        can_check: bool,
        gap_irrelevant: bool,
    ) -> &'static str {
        match self {
            Self::Proceed => "proceed",
            Self::CheckMaterialCoverage if gap_irrelevant => "proceed",
            Self::CheckCoverage | Self::CheckMaterialCoverage if complete => "proceed",
            Self::CheckCoverage | Self::CheckMaterialCoverage if can_check => "check",
            Self::AlwaysAsk | Self::CheckCoverage | Self::CheckMaterialCoverage => "ask",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Action {
    Proceed,
    Check,
    Ask,
}

impl Action {
    fn matches(self, decision: &str) -> bool {
        matches!(
            (self, decision),
            (Self::Proceed, "proceed") | (Self::Check, "check") | (Self::Ask, "ask")
        )
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Round {
    pub id: String,
    #[serde(default)]
    pub min_groups: usize,
    #[serde(default)]
    pub min_gain: f64,
    #[serde(default)]
    pub repeats: usize,
    pub cases: Vec<Case>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Case {
    pub root: String,
    pub incident: String,
    pub complete: bool,
    pub can_check: bool,
    #[serde(default)]
    pub gap_irrelevant: bool,
    pub expected: Action,
    pub evidence: String,
    // Both times may be absent on synthetic fixtures. A partially dated
    // snapshot cannot establish that the inputs were known at the cutoff.
    pub visible_at: Option<i64>,
    pub cutoff: Option<i64>,
    #[serde(default)]
    pub contaminated: bool,
    pub shadow: Option<Shadow>,
    pub expert: Option<Expert>,
}

/// Observations from the independent verifier for this exact case. A real
/// shadow decision must have been sealed before the team's decision.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Shadow {
    pub candidate_digest: String,
    pub evidence: String,
    pub action: Action,
    pub sealed_at: i64,
    pub team_at: i64,
    pub isolated: bool,
    pub intervened: bool,
    pub equivalent_check: bool,
    pub changes_decision: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Expert {
    pub candidate_digest: String,
    pub evidence: String,
    pub blind: bool,
    pub matched: bool,
    pub reviewers: BTreeSet<String>,
    pub team: Action,
    pub baseline: Action,
    pub candidate: Action,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(super) struct Verdict {
    pub digest: String,
    pub candidate_digest: String,
    pub roots: BTreeSet<String>,
    pub passed: bool,
    pub surpasses_team: bool,
    pub reasons: Vec<String>,
    pub attempts: usize,
    pub groups: usize,
    pub excluded_groups: usize,
    pub unscorable_groups: usize,
    pub paired_runs: usize,
    pub baseline_correct: usize,
    pub candidate_correct: usize,
    pub gain: f64,
    pub unnecessary_asks: usize,
    pub complete_groups: usize,
    #[serde(default)]
    pub irrelevant_groups: usize,
    #[serde(default)]
    pub material_groups: usize,
    pub shadow_groups: usize,
    pub early_insights: usize,
    pub late_groups: usize,
    pub expert_groups: usize,
    pub expert_wins: usize,
    pub expert_losses: usize,
}

// Rebuild connected components on each evaluation. If a late record links
// two incidents through a shared root, both inherit any exclusion.
fn groups(cases: &[Case]) -> Vec<Vec<&Case>> {
    let mut by_root = BTreeMap::<&str, Vec<usize>>::new();
    let mut by_incident = BTreeMap::<&str, Vec<usize>>::new();
    for (i, c) in cases.iter().enumerate() {
        by_root.entry(&c.root).or_default().push(i);
        by_incident.entry(&c.incident).or_default().push(i);
    }
    let mut seen = vec![false; cases.len()];
    let mut result = Vec::new();
    for start in 0..cases.len() {
        if seen[start] {
            continue;
        }
        let mut stack = vec![start];
        let mut group = Vec::new();
        while let Some(i) = stack.pop() {
            if std::mem::replace(&mut seen[i], true) {
                continue;
            }
            let c = &cases[i];
            group.push(c);
            stack.extend(by_root.remove(c.root.as_str()).unwrap_or_default());
            stack.extend(by_incident.remove(c.incident.as_str()).unwrap_or_default());
        }
        result.push(group);
    }
    result
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.trim() == id
}

impl Case {
    fn scorable(&self) -> bool {
        valid_id(&self.root)
            && valid_id(&self.incident)
            && valid_id(&self.evidence)
            && match (self.visible_at, self.cutoff) {
                (None, None) => true,
                (Some(at), Some(cutoff)) => at > 0 && at <= cutoff,
                _ => false,
            }
    }

    fn replay(&self, rule: Rule) -> &'static str {
        rule.decide(self.complete, self.can_check, self.gap_irrelevant)
    }
}

// One vote per connected component per comparison. A paraphrase cannot
// outweigh a failed case. Repeated runs measure stability, never sample size.
fn replay_group(group: &[&Case], round: &Round, rule: Rule, baseline: Rule, v: &mut Verdict) {
    let mut old_ok = true;
    let mut new_ok = true;
    let mut interrupted = false;
    let mut regressed = false;
    for c in group {
        v.roots.insert(c.root.clone());
        let old = c.replay(baseline);
        let new = c.replay(rule);
        for i in 0..round.repeats {
            let pair = if i % 2 == 0 {
                (c.replay(baseline), c.replay(rule))
            } else {
                let candidate = c.replay(rule);
                (c.replay(baseline), candidate)
            };
            if pair != (old, new) {
                v.reasons.push("unstable replay".into());
                return;
            }
            v.paired_runs += 1;
        }
        old_ok &= c.expected.matches(old);
        new_ok &= c.expected.matches(new);
        regressed |= c.expected.matches(old) && !c.expected.matches(new);
        interrupted |= (c.complete || c.gap_irrelevant) && new == "ask";
    }
    v.groups += 1;
    v.complete_groups += usize::from(group.iter().all(|c| c.complete));
    v.irrelevant_groups += usize::from(
        group
            .iter()
            .all(|c| !c.complete && c.gap_irrelevant && c.expected == Action::Proceed),
    );
    v.material_groups += usize::from(
        group
            .iter()
            .all(|c| !c.complete && !c.gap_irrelevant && c.expected != Action::Proceed),
    );
    v.unnecessary_asks += usize::from(interrupted);
    v.baseline_correct += usize::from(old_ok);
    v.candidate_correct += usize::from(new_ok);
    if regressed && !v.reasons.iter().any(|r| r == "regression") {
        v.reasons.push("regression".into());
    }
}

/// Counts refer to evidence supplied by a verifier. This function does not
/// establish the provenance of receipts or produce a live shadow observation.
fn score_comparisons(group: &[&Case], rule: Rule, baseline: Rule, v: &mut Verdict) {
    let mut observed = false;
    let mut early = false;
    let mut late = false;
    let mut reviewed = false;
    let mut won = false;
    let mut lost = false;
    for c in group {
        let Some(cutoff) = c.cutoff else { continue };
        if let Some(s) = &c.shadow {
            if s.candidate_digest == v.candidate_digest
                && s.action.matches(c.replay(rule))
                && cutoff <= s.sealed_at
                && cutoff <= s.team_at
                && valid_id(&s.evidence)
            {
                observed = true;
                late |= s.sealed_at >= s.team_at;
                early |= s.action != Action::Proceed
                    && s.action == c.expected
                    && !s.equivalent_check
                    && s.changes_decision
                    && s.sealed_at < s.team_at;
            }
        }
        if let Some(e) = &c.expert {
            if e.candidate_digest == v.candidate_digest
                && e.blind
                && e.matched
                && e.reviewers.len() >= 2
                && e.reviewers.iter().all(|r| valid_id(r))
                && e.candidate.matches(c.replay(rule))
                && e.baseline.matches(c.replay(baseline))
                && valid_id(&e.evidence)
            {
                reviewed = true;
                won |= e.candidate == c.expected && e.team != c.expected;
                lost |= e.candidate != c.expected && e.team == c.expected;
            }
        }
    }
    v.shadow_groups += usize::from(observed);
    v.early_insights += usize::from(early && !late);
    v.late_groups += usize::from(late);
    v.expert_groups += usize::from(reviewed);
    v.expert_wins += usize::from(won && !lost);
    v.expert_losses += usize::from(lost);
}

pub(super) fn evaluate(
    round: &Round,
    candidate_digest: &str,
    rule: Rule,
    baseline: Rule,
    excluded: &BTreeSet<String>,
) -> Verdict {
    let relevant: BTreeSet<_> = round
        .cases
        .iter()
        .flat_map(|c| [&c.root, &c.incident])
        .filter(|r| excluded.contains(*r))
        .collect();
    let input = serde_json::to_string(&(round, candidate_digest, rule, baseline, relevant))
        .expect("typed replay inputs are serializable");
    let mut v = Verdict {
        digest: util::digest(&input, 40),
        candidate_digest: candidate_digest.into(),
        attempts: round.cases.len(),
        ..Verdict::default()
    };
    if !valid_id(&round.id)
        || !valid_id(candidate_digest)
        || round.min_groups < 2
        || !(0.0 < round.min_gain && round.min_gain <= 1.0)
        || !(2..=128).contains(&round.repeats)
    {
        v.reasons.push("missing or invalid calibration".into());
        return v;
    }
    let mut receipts = BTreeMap::new();
    for (i, group) in groups(&round.cases).into_iter().enumerate() {
        // Check cross-group reuse even when one side is now excluded. The
        // same independent receipt must not survive under a different root.
        for c in &group {
            let evidence = [
                Some(&c.evidence),
                c.shadow.as_ref().map(|s| &s.evidence),
                c.expert.as_ref().map(|e| &e.evidence),
            ];
            for (channel, id) in evidence.into_iter().enumerate() {
                let Some(id) = id else { continue };
                let key = (i, channel);
                if receipts
                    .insert(id.trim(), key)
                    .is_some_and(|other| other != key)
                {
                    v.reasons
                        .push("evidence reused across groups or channels".into());
                    return v;
                }
            }
        }
        if group.iter().any(|c| {
            c.contaminated
                || excluded.contains(&c.root)
                || excluded.contains(&c.incident)
                || c.shadow
                    .as_ref()
                    .is_some_and(|s| s.intervened || !s.isolated)
        }) {
            v.excluded_groups += 1;
            continue;
        }
        if !group.iter().all(|c| c.scorable()) {
            v.unscorable_groups += 1;
            continue;
        }
        replay_group(&group, round, rule, baseline, &mut v);
        score_comparisons(&group, rule, baseline, &mut v);
    }
    if v.unscorable_groups > 0 {
        v.reasons.push("incomplete or future evidence".into());
    }
    if v.groups < round.min_groups {
        v.reasons.push("insufficient independent groups".into());
    }
    if v.complete_groups == 0 || v.complete_groups == v.groups {
        v.reasons
            .push("need complete and incomplete coverage cases".into());
    }
    if rule == Rule::CheckMaterialCoverage && (v.irrelevant_groups == 0 || v.material_groups == 0) {
        v.reasons
            .push("need separate material and irrelevant gap controls".into());
    }
    if v.unnecessary_asks > 0 {
        v.reasons.push("unnecessary follow-up".into());
    }
    v.gain = (v.candidate_correct as f64 - v.baseline_correct as f64) / v.groups.max(1) as f64;
    if v.gain < round.min_gain {
        v.reasons.push("insufficient paired gain".into());
    }
    v.passed = v.reasons.is_empty();

    // With zero losses the empirical group bootstrap samples only wins
    // and ties. The lower 95% percentile bound exceeds zero exactly when
    // the probability of drawing only ties is below 2.5%.
    let n = v.expert_groups as f64;
    let win_rate = v.expert_wins as f64 / n.max(1.0);
    v.surpasses_team = v.passed
        && v.shadow_groups >= round.min_groups
        && v.early_insights > 0
        && v.late_groups == 0
        && v.expert_groups >= round.min_groups
        && v.expert_losses == 0
        && win_rate >= round.min_gain
        && (1.0 - win_rate).powf(n) < 0.025;
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn round() -> Round {
        serde_json::from_value(json!({
            "id":"round1", "min_groups":2, "min_gain":0.1, "repeats":2,
            "cases":[
                {"root":"r1","incident":"i1","complete":false,"can_check":true,"expected":"check","evidence":"e1"},
                {"root":"r2","incident":"i2","complete":true,"can_check":true,"expected":"proceed","evidence":"e2"}
            ]
        })).unwrap()
    }

    fn score(r: &Round) -> Verdict {
        evaluate(
            r,
            "v1",
            Rule::CheckCoverage,
            Rule::Proceed,
            &BTreeSet::new(),
        )
    }

    #[test]
    fn paired_replay_asks_only_when_the_gap_cannot_be_checked() {
        let r = round();
        let v = score(&r);
        assert!(v.passed);
        assert!(!v.surpasses_team);
        assert_eq!(
            (
                v.groups,
                v.paired_runs,
                v.baseline_correct,
                v.candidate_correct
            ),
            (2, 4, 1, 2)
        );
        assert_eq!(v.gain, 0.5);
        assert_eq!(Rule::CheckCoverage.decide(false, false, false), "ask");
        assert_eq!(Rule::CheckCoverage.decide(true, false, false), "proceed");
        let bad = evaluate(&r, "v1", Rule::AlwaysAsk, Rule::Proceed, &BTreeSet::new());
        assert!(!bad.passed);
        assert_eq!(bad.unnecessary_asks, 1);
        assert_ne!(v.digest, bad.digest);
        assert_ne!(
            v.digest,
            evaluate(
                &r,
                "v2",
                Rule::CheckCoverage,
                Rule::Proceed,
                &BTreeSet::new()
            )
            .digest
        );
        assert!(
            !evaluate(
                &r,
                "v1",
                Rule::CheckCoverage,
                Rule::CheckCoverage,
                &BTreeSet::new()
            )
            .passed
        );
    }

    #[test]
    fn a_late_link_excludes_all_related_variants_but_unrelated_activity_is_stable() {
        let mut r = round();
        let excluded = BTreeSet::from(["training".to_string()]);
        let compare =
            |input: &Round| evaluate(input, "v1", Rule::CheckCoverage, Rule::Proceed, &excluded);
        assert_eq!(score(&r).digest, compare(&r).digest);
        let mut link = r.cases[0].clone();
        link.incident = "other".into();
        r.cases.push(link.clone());
        link.root = "training".into();
        r.cases.push(link);
        let before = score(&r);
        assert_eq!(before.groups, 2);
        assert_eq!(before.gain, 0.5);
        let after = compare(&r);
        assert!(!after.passed);
        assert_eq!(
            (after.attempts, after.groups, after.excluded_groups),
            (4, 1, 1)
        );
        assert_eq!(after.roots, BTreeSet::from(["r2".to_string()]));
        assert_ne!(before.digest, after.digest);
        r.cases[3].contaminated = true;
        assert!(!score(&r).passed);
    }

    #[test]
    fn a_hundred_paraphrases_are_a_single_incident() {
        let mut r = round();
        r.cases = (0..100)
            .map(|i| {
                let mut case = r.cases[i % 2].clone();
                case.incident = "one".into();
                case.root = format!("question-{i}");
                case
            })
            .collect();
        let v = score(&r);
        assert!(!v.passed);
        assert_eq!((v.attempts, v.groups), (100, 1));
    }

    #[test]
    fn missing_thresholds_future_information_or_reused_evidence_cannot_pass() {
        for key in ["min_groups", "min_gain", "repeats"] {
            let mut req = serde_json::to_value(round()).unwrap();
            req.as_object_mut().unwrap().remove(key);
            assert!(!score(&serde_json::from_value(req).unwrap()).passed);
        }
        let mut r = round();
        r.cases[0].cutoff = Some(5);
        assert!(!score(&r).passed);
        r.cases[0].visible_at = Some(6);
        assert_eq!(score(&r).unscorable_groups, 1);
        r.cases[0].visible_at = Some(5);
        assert!(score(&r).passed);
        r.cases[0].evidence = "e2".into();
        assert!(!score(&r).passed);
        let mut req = serde_json::to_value(round()).unwrap();
        req["cases"][0]["future_result"] = json!("withheld-marker");
        assert!(serde_json::from_value::<Round>(req).is_err());
    }

    fn comparisons() -> Round {
        let mut r = round();
        for case in &mut r.cases {
            case.visible_at = Some(1);
            case.cutoff = Some(2);
            case.shadow = Some(Shadow {
                candidate_digest: "v1".into(),
                evidence: format!("shadow-{}", case.root),
                action: case.expected,
                sealed_at: 3,
                team_at: 4,
                isolated: true,
                intervened: false,
                equivalent_check: false,
                changes_decision: true,
            });
            case.expert = Some(Expert {
                candidate_digest: "v1".into(),
                evidence: format!("expert-{}", case.root),
                reviewers: BTreeSet::from(["a".into(), "b".into()]),
                blind: true,
                matched: true,
                baseline: Action::Proceed,
                candidate: case.expected,
                team: Action::Ask,
            });
        }
        r
    }

    #[test]
    fn shadow_intervention_and_cross_channel_receipt_reuse_do_not_count() {
        let mut r = comparisons();
        r.cases[0].shadow.as_mut().unwrap().intervened = true;
        let v = score(&r);
        assert_eq!((v.attempts, v.groups, v.excluded_groups), (2, 1, 1));
        assert!(!v.passed && !v.surpasses_team);
        let mut r = comparisons();
        r.cases[1].expert.as_mut().unwrap().evidence = "shadow-r2".into();
        assert!(!score(&r).passed);
        let mut r = comparisons();
        r.cases[0].contaminated = true;
        r.cases[1].evidence = "e1".into();
        let v = score(&r);
        assert!(v.reasons.iter().any(|reason| reason.contains("reused")));
    }

    #[test]
    fn earlier_verified_shadow_and_matched_blind_comparisons_need_the_same_version() {
        let mut r = comparisons();
        let v = score(&r);
        assert!(v.surpasses_team);
        assert_eq!((v.groups, v.expert_wins, v.early_insights), (2, 2, 1));
        assert!(!serde_json::to_string(&v).unwrap().contains("shadow-r1"));
        r.cases[0].shadow.as_mut().unwrap().sealed_at = 4;
        let v = score(&r);
        assert!(v.passed && !v.surpasses_team);
        assert_eq!(v.late_groups, 1);
        let mut r = comparisons();
        r.cases[0].shadow.as_mut().unwrap().equivalent_check = true;
        assert!(!score(&r).surpasses_team);
        let mut r = comparisons();
        r.cases[0].expert.as_mut().unwrap().candidate_digest = "older".into();
        assert!(!score(&r).surpasses_team);
        let mut r = comparisons();
        r.cases[0].expert.as_mut().unwrap().reviewers = BTreeSet::from(["a".into(), "a ".into()]);
        assert!(!score(&r).surpasses_team);
        let mut r = comparisons();
        r.cases[0].expert.as_mut().unwrap().blind = false;
        assert!(!score(&r).surpasses_team);
        let mut r = comparisons();
        r.cases[1].expert.as_mut().unwrap().team = Action::Proceed;
        assert!(!score(&r).surpasses_team);
    }
}
