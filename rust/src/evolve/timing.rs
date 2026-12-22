//! Read-only investment timing for RSI-013. Queue scores still decide *order*.
//! The caller supplies a dated snapshot of facts the activity log cannot tell us
//! (e.g. a customer's window). No clock, ledger, scheduling or approval side effects.

use super::queue::{Entry, Estimate, Queue};
use crate::bail;
use crate::util::{self, HarnessError, Result};
use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    as_of: String,
    cases: Vec<Case>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Authorization {
    Granted,
    Required,
    #[default]
    Unknown,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Signal {
    ApprovalGap,
    DeliveryHarm,
    UnblocksOthers,
    Falsified,
    NoDemand,
    #[default]
    None,
}

/// Only compare numbers expressed in the same unit. Review includes retests.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Cost {
    save: Estimate,
    delay: Estimate,
    review: Estimate,
    basis: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pilot {
    question: String,
    max_tokens: u64,
    max_cost_micro: u64,
    stop_if: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Wait {
    owner: String,
    trigger: String,
    review_at: String,
    fallback: String,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    version: String,
    #[serde(default)]
    hypothesis: String,
    #[serde(default)]
    evidence: Vec<String>,
    #[serde(default)]
    reconsider_if: String,
    #[serde(default)]
    authorization: Authorization,
    #[serde(default)]
    signal: Signal,
    latest_start: Option<String>,
    #[serde(default)]
    costs: BTreeMap<String, Cost>,
    pilot: Option<Pilot>,
    wait: Option<Wait>,
}

#[derive(Serialize)]
struct Advice {
    #[serde(flatten)]
    case: Case,
    decision: &'static str,
    reason: String,
    next: String,
}

#[derive(Serialize)]
pub struct Report {
    as_of: String,
    decisions: Vec<Advice>,
}

fn timestamp(value: &str) -> Result<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(value).map_err(|_| {
        HarnessError::new(format!(
            "expected RFC 3339 timestamp with offset, got {value:?}"
        ))
    })
}

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

impl Case {
    fn bind(&mut self, entry: &Entry) -> Result<()> {
        if !blank(&self.hypothesis) && self.hypothesis != entry.plan.hypothesis {
            bail!("{}: hypothesis differs from the current queue", self.id);
        }
        self.hypothesis.clone_from(&entry.plan.hypothesis);
        if blank(&self.reconsider_if) {
            self.reconsider_if.clone_from(&entry.plan.falsification);
        }
        for source in &entry.plan.source {
            if !self.evidence.contains(source) {
                self.evidence.push(source.clone());
            }
        }
        Ok(())
    }

    fn assess(self, now: DateTime<FixedOffset>) -> Result<Advice> {
        if blank(&self.version)
            || blank(&self.hypothesis)
            || blank(&self.reconsider_if)
            || self.evidence.is_empty()
            || self.evidence.iter().any(|s| blank(s))
        {
            bail!(
                "{}: supply version, hypothesis, evidence and reconsider_if",
                self.id
            );
        }
        let latest = self.latest_start.as_deref().map(timestamp).transpose()?;
        if let Some(p) = &self.pilot {
            if blank(&p.question) || blank(&p.stop_if) {
                bail!("{}: pilot needs a question and a stop condition", self.id);
            }
        }
        let mut review_at = None;
        if let Some(w) = &self.wait {
            if blank(&w.owner) || blank(&w.trigger) || blank(&w.fallback) {
                bail!("{}: wait needs an owner, trigger and fallback", self.id);
            }
            review_at = Some(timestamp(&w.review_at)?);
        }
        let balance = self.balance()?;
        let (decision, reason, action) = self.decide(now, latest, review_at, balance);
        let next = match self.authorization {
            Authorization::Granted => action,
            _ if decision == "stop" || decision == "owner_review" => action,
            _ => format!("Ask the owner before acting. Proposed step: {action}"),
        };
        Ok(Advice {
            case: self,
            decision,
            reason: reason.into(),
            next,
        })
    }

    // Compare only declared dimensions. An unknown or a tradeoff prevents
    // one resource from silently buying another (e.g. tokens for human time).
    fn balance(&self) -> Result<Balance> {
        let mut result = Balance::Tie;
        for (unit, c) in &self.costs {
            if !matches!(
                unit.as_str(),
                "human_minutes" | "elapsed_minutes" | "tokens" | "cost_micro"
            ) || blank(&c.basis)
            {
                bail!("{}: invalid unit or missing cost basis for {unit}", self.id);
            }
            for amount in [&c.save, &c.delay, &c.review] {
                if amount
                    .value()
                    .map_or_else(|| blank(amount.why()), |x| x < 0.0 || !x.is_finite())
                {
                    bail!(
                        "{}: {unit} needs non-negative amounts or unknown with a reason",
                        self.id
                    );
                }
            }
            let (Some(save), Some(delay), Some(review)) =
                (c.save.value(), c.delay.value(), c.review.value())
            else {
                result = Balance::Uncertain;
                continue;
            };
            let cost = delay + review;
            if !cost.is_finite() {
                bail!("{}: delay plus review overflows for {unit}", self.id);
            }
            // A single rounding error (e.g. 0.1 + 0.2 vs 0.3) is no advantage.
            if (save - cost).abs() <= f64::EPSILON * save.max(cost) {
                continue;
            }
            result = match (result, save > cost) {
                (Balance::Tie | Balance::Wait, true) => Balance::Wait,
                (Balance::Tie | Balance::Act, false) => Balance::Act,
                _ => Balance::Uncertain,
            };
        }
        Ok(result)
    }

    fn decide(
        &self,
        now: DateTime<FixedOffset>,
        latest: Option<DateTime<FixedOffset>>,
        review: Option<DateTime<FixedOffset>>,
        balance: Balance,
    ) -> (&'static str, &'static str, String) {
        match self.signal {
            Signal::ApprovalGap => {
                return (
                    "now",
                    "approval information missing",
                    "Recover the authoritative request before proceeding.".into(),
                )
            }
            Signal::DeliveryHarm => {
                return (
                    "now",
                    "delivery is already impaired",
                    "Contain the damage with a reversible step.".into(),
                )
            }
            Signal::Falsified => {
                return (
                    "stop",
                    "hypothesis falsified",
                    "Keep the counterexample and stop promoting this claim.".into(),
                )
            }
            Signal::NoDemand => {
                return (
                    "stop",
                    "demand has disappeared",
                    "Stop expanding and retain the evidence.".into(),
                )
            }
            _ => {}
        }
        if latest.is_some_and(|t| now >= t) {
            return (
                "now",
                "latest start reached",
                self.wait.as_ref().map_or_else(
                    || "Use the current delivery path.".into(),
                    |w| w.fallback.clone(),
                ),
            );
        }
        if matches!(self.signal, Signal::UnblocksOthers) {
            return (
                "now",
                "one attempt unblocks others",
                "Fund one attempt and have a second worker check reuse.".into(),
            );
        }
        if matches!(balance, Balance::Act) {
            return (
                "now",
                "delay and review outweigh savings",
                "Start with the smallest reversible step.".into(),
            );
        }
        if let Some(p) = &self.pilot {
            return (
                "pilot",
                "a bounded check could change the decision",
                format!(
                    "{} Limit: {} tokens, {} micro-USD. Stop if: {}",
                    p.question, p.max_tokens, p.max_cost_micro, p.stop_if
                ),
            );
        }
        if let (Balance::Wait, Some(w), Some(at)) = (balance, &self.wait, review) {
            if at > now && latest.is_none_or(|end| at <= end) {
                return (
                    "wait",
                    "savings exceed delay and review",
                    format!(
                        "{}: review on {} or by {}. Fallback: {}",
                        w.owner, w.trigger, w.review_at, w.fallback
                    ),
                );
            }
            return (
                "owner_review",
                "review is overdue or after the latest start",
                format!(
                    "Ask the owner to reassess. Proposed fallback: {}",
                    w.fallback
                ),
            );
        }
        let reason = match balance {
            Balance::Uncertain => "unknown costs or conflicting units",
            Balance::Wait => "missing review plan",
            _ => "no demonstrated advantage",
        };
        (
            "owner_review",
            reason,
            "Ask the owner for the missing evidence or tradeoff.".into(),
        )
    }
}

#[derive(Clone, Copy)]
enum Balance {
    Tie,
    Wait,
    Act,
    Uncertain,
}

pub fn assess(queue: &Queue, file: &str) -> Result<Report> {
    let input: Input = serde_json::from_slice(&std::fs::read(file)?)
        .map_err(|e| HarnessError::new(format!("invalid --timing file {file}: {e}")))?;
    let now = timestamp(&input.as_of)?;
    let mut cases = BTreeMap::new();
    let mut external = Vec::new();
    for c in input.cases {
        let id = c.id.clone();
        if id.strip_prefix("external:").is_some_and(|s| !blank(s)) {
            external.push(id.clone());
        }
        if cases.insert(id.clone(), c).is_some() {
            bail!("duplicate timing id {id}");
        }
    }
    let mut decisions = Vec::new();
    for entry in queue
        .ranked
        .iter()
        .chain(&queue.exploration)
        .chain(&queue.reopened)
    {
        let mut c = cases.remove(&entry.id).unwrap_or_else(|| Case {
            id: entry.id.clone(),
            version: util::digest(&entry.plan.hypothesis, 12),
            ..Case::default()
        });
        c.bind(entry)?;
        decisions.push(c.assess(now)?);
    }
    // Historical studies can supply standalone cases without fabricating live
    // queue signals. An absent, suppressed or misspelled Q-id is never admitted.
    for id in external {
        if let Some(c) = cases.remove(&id) {
            decisions.push(c.assess(now)?);
        }
    }
    if let Some(id) = cases.keys().next() {
        bail!("{id}: no active candidate in this view. Check the id or use --all.");
    }
    Ok(Report {
        as_of: input.as_of,
        decisions,
    })
}

impl Report {
    pub fn text(&self) -> String {
        let mut lines = vec![format!(
            "Timing at {} (advice only, no grant or dispatch):",
            self.as_of
        )];
        for advice in &self.decisions {
            let c = &advice.case;
            let permission = match c.authorization {
                Authorization::Granted => "granted",
                Authorization::Required => "required",
                Authorization::Unknown => "unknown",
            };
            lines.push(format!(
                "{} @{}  {}  authorization: {permission}  {}",
                c.id, c.version, advice.decision, c.hypothesis
            ));
            lines.push(format!("  evidence: {}", c.evidence.join(", ")));
            if let Some(latest) = &c.latest_start {
                lines.push(format!("  latest start: {latest}"));
            }
            for (unit, cost) in &c.costs {
                lines.push(format!(
                    "  {unit}: save {}, delay {}, review {} ({})",
                    cost.save.show(),
                    cost.delay.show(),
                    cost.review.show(),
                    cost.basis
                ));
            }
            lines.push(format!(
                "  why: {}\n  next: {}\n  reconsider if: {}",
                advice.reason, advice.next, c.reconsider_if
            ));
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn opportunity() -> Case {
        serde_json::from_value(json!({
            "id":"external:reuse", "version":"1", "hypothesis":"Borrow the upstream adapter",
            "evidence":["drill-1"],"reconsider_if":"The client pins the old interface",
            "costs":{"human_minutes":{"save":30,"delay":10,"review":5,"basis":"one rollout"}},
            "latest_start":"2026-12-25T14:00:00+02:00",
            "wait":{"owner":"A","review_at":"2026-12-25T12:00:00Z",
                    "trigger":"API shipped","fallback":"Keep the current adapter."}
        }))
        .unwrap()
    }

    fn check(c: Case) -> Advice {
        c.assess(timestamp("2026-12-24T12:00:00Z").unwrap())
            .unwrap()
    }

    #[test]
    fn deadline_uses_the_supplied_instant_and_never_grants_permission() {
        assert_eq!(check(opportunity()).decision, "wait");
        let mut late = opportunity();
        late.latest_start = Some("2026-12-25T11:59:59Z".into());
        assert_eq!(check(late).decision, "owner_review");
        let due = opportunity()
            .assess(timestamp("2026-12-25T12:00:00Z").unwrap())
            .unwrap();
        assert_eq!(due.decision, "now");
        assert!(due.next.contains("Ask the owner") && due.next.contains("current adapter"));
        let mut past = opportunity();
        past.wait.as_mut().unwrap().review_at = "2026-12-24T10:00:00Z".into();
        past.authorization = Authorization::Required;
        let review = check(past);
        assert_eq!(review.decision, "owner_review");
        assert!(review.next.starts_with("Ask the owner"));
        assert!(review
            .next
            .contains("Proposed fallback: Keep the current adapter."));
    }

    #[test]
    fn rounding_cannot_turn_a_tie_into_a_reason_to_act() {
        let mut c = opportunity();
        let cost = c.costs.get_mut("human_minutes").unwrap();
        cost.save = Estimate::known(0.3);
        cost.delay = Estimate::known(0.1);
        cost.review = Estimate::known(0.2);
        assert_eq!(check(c).decision, "owner_review");
    }

    #[test]
    fn risk_and_shared_work_take_precedence_over_waiting() {
        for signal in [
            Signal::ApprovalGap,
            Signal::DeliveryHarm,
            Signal::UnblocksOthers,
        ] {
            let mut c = opportunity();
            c.signal = signal;
            assert_eq!(check(c).decision, "now");
        }
        let mut c = opportunity();
        c.signal = Signal::NoDemand;
        assert_eq!(check(c).decision, "stop");
    }

    #[test]
    fn neither_review_cost_nor_human_time_disappears_into_a_token_price() {
        let mut c = opportunity();
        c.costs.get_mut("human_minutes").unwrap().review = Estimate::known(21.);
        assert_eq!(check(c).decision, "now");
        for price in [100., 1.] {
            let mut c = opportunity();
            c.costs.insert(
                "cost_micro".into(),
                Cost {
                    save: Estimate::known(0.),
                    delay: Estimate::known(price),
                    review: Estimate::known(0.),
                    basis: "estimated cost of postponed savings".into(),
                },
            );
            assert_eq!(check(c).decision, "owner_review");
        }
        let mut c = opportunity();
        c.wait = None;
        assert_eq!(check(c).decision, "owner_review");
    }

    #[test]
    fn reject_unusable_plans_and_invalid_costs() {
        let now = timestamp("2026-12-24T12:00:00Z").unwrap();
        assert!(timestamp("2026-12-24T12:00:00").is_err());
        let mut c = opportunity();
        c.wait.as_mut().unwrap().owner.clear();
        assert!(c.assess(now).is_err());
        let mut c = opportunity();
        c.costs.get_mut("human_minutes").unwrap().delay = Estimate::known(-1.);
        assert!(c.assess(now).is_err());
        let mut c = opportunity();
        let cost = c.costs.get_mut("human_minutes").unwrap();
        cost.delay = Estimate::known(f64::MAX);
        cost.review = Estimate::known(f64::MAX);
        assert!(c.assess(now).is_err());
    }
}
