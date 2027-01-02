//! Every attempt consumes resources, including failed attempts. A call or an approval
//! may be reported by several attempts. Its stable id identifies the work being counted.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Cost {
    usage: Option<Vec<Call>>,
    decisions: Option<Vec<Decision>>,
    // Legacy files supplied the whole list. Live measurements start partial.
    decisions_complete: Option<bool>,
    zero_evidence: Option<String>,
}

/// Also accept the exact shape written by usage::keep_call, including unknown usage.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
enum Call {
    Report(Usage),
    Native {
        at: String,
        id: String,
        model: Option<String>,
        subagent: String,
        usage: Option<Tokens>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Tokens {
    input: Option<u64>,
    output: Option<u64>,
    cache_read: Option<u64>,
    cache_write: Option<u64>,
}

impl Call {
    fn id(&self) -> &str {
        match self {
            Self::Report(row) => &row.id,
            Self::Native { id, .. } => id,
        }
    }

    fn observation(&self) -> Usage {
        match self {
            Self::Report(row) => row.clone(),
            Self::Native { id, usage, .. } => {
                // meter already subtracted cached input before keep_call wrote this row.
                let tokens = usage.as_ref();
                Usage {
                    id: id.clone(),
                    input_tokens: tokens.and_then(|t| t.input),
                    output_tokens: tokens.and_then(|t| t.output),
                    cache_read: tokens.and_then(|t| t.cache_read),
                    cache_write: tokens.and_then(|t| t.cache_write),
                    cost_usd: None,
                    evidence: format!("usage:{id}"),
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Usage<E = String> {
    id: String,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_read: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_write: Option<u64>,
    cost_usd: Option<f64>,
    evidence: E,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Decision<E = String> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    activity: Option<String>,
    id: String,
    human_minutes: Option<f64>,
    wait_minutes: Option<f64>,
    evidence: E,
}

impl Cost {
    pub(super) fn check_context(&self, model: &str, as_of: DateTime<Utc>) -> Result<(), String> {
        for call in self.usage.iter().flatten() {
            if let Call::Native {
                at,
                id,
                model: observed,
                ..
            } = call
            {
                if model.trim().is_empty() || observed.as_deref() != Some(model) {
                    return Err(format!(
                        "usage {id}: missing model or model differs from {model}"
                    ));
                }
                let at = DateTime::parse_from_rfc3339(at)
                    .map_err(|_| format!("usage {id}: invalid timestamp"))?;
                if at > as_of {
                    return Err(format!("usage {id}: call after as_of"));
                }
            }
        }
        Ok(())
    }

    pub(super) fn ids(&self) -> Vec<(&'static str, &str)> {
        let usage = self.usage.iter().flatten().map(|u| ("usage", u.id()));
        let decisions = self
            .decisions
            .iter()
            .flatten()
            .map(|d| ("decisions", d.id.as_str()));
        usage
            .chain(decisions)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}

#[derive(Debug, Default, Serialize)]
struct Known {
    interventions: Option<u64>,
    human_minutes: Option<f64>,
    wait_minutes: Option<f64>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cost_usd: Option<f64>,
}

#[derive(Debug, Serialize)]
pub(super) struct Summary {
    pub(super) interventions: Option<u64>,
    pub(super) human_minutes: Option<f64>,
    pub(super) wait_minutes: Option<f64>,
    pub(super) input_tokens: Option<u64>,
    pub(super) output_tokens: Option<u64>,
    pub(super) cost_usd: Option<f64>,
    known: Known,
    missing: Vec<String>,
    usage: Vec<Usage<BTreeSet<String>>>,
    decisions: Vec<Decision<BTreeSet<String>>>,
}

fn validate(id: &str, evidence: &str) -> Result<(), String> {
    if id.is_empty() || id.trim() != id || id.contains(char::is_control) {
        return Err("cost record needs a stable id without surrounding whitespace".into());
    }
    if evidence.trim().is_empty() {
        return Err(format!("cost record {id} needs evidence"));
    }
    Ok(())
}

// Complementary observations can fill gaps, but neither source can overwrite the other.
fn merge<T: PartialEq>(
    id: &str,
    field: &str,
    slot: &mut Option<T>,
    value: Option<T>,
) -> Result<(), String> {
    if value.is_some() {
        if slot.is_some() && *slot != value {
            return Err(format!("conflicting {field} for {id}"));
        }
        *slot = value;
    }
    Ok(())
}

fn add_amount(total: f64, value: f64) -> Option<f64> {
    let sum = total + value;
    (value >= 0.0 && sum.is_finite()).then_some(sum)
}

/// Preserve a subtotal when coverage is incomplete. Missing one metric leaves the others intact.
fn total<'a, T: Default + Copy>(
    field: &str,
    rows: impl Iterator<Item = (&'a str, Option<T>)>,
    add: fn(T, T) -> Option<T>,
    mut complete: bool,
    known: &mut Option<T>,
    missing: &mut Vec<String>,
) -> Result<Option<T>, String> {
    for (id, value) in rows {
        if let Some(value) = value {
            *known = Some(
                add(known.unwrap_or_default(), value)
                    .ok_or_else(|| format!("invalid or overflowing {field} for {id}"))?,
            );
        } else {
            complete = false;
            missing.push(format!("{id}: missing {field}"));
        }
    }
    Ok(complete.then(|| *known.get_or_insert_with(T::default)))
}

pub(super) fn summarize<'a>(costs: impl Iterator<Item = &'a Cost>) -> Result<Summary, String> {
    let mut usage = BTreeMap::<&str, Usage<BTreeSet<String>>>::new();
    let mut decisions = BTreeMap::<&str, Decision<BTreeSet<String>>>::new();
    let mut missing = Vec::new();
    let mut known = Known::default();
    let (mut all_usage, mut all_decisions) = (true, true);
    let mut attempts = 0usize;
    for cost in costs {
        attempts += 1;
        if let Some(calls) = &cost.usage {
            if calls.is_empty() {
                known.input_tokens = Some(0);
                known.output_tokens = Some(0);
                known.cost_usd = Some(0.0);
            }
            for source in calls {
                let id = source.id();
                let call = source.observation();
                validate(id, &call.evidence)?;
                let row = usage.entry(id).or_default();
                row.id = call.id;
                row.evidence.insert(call.evidence);
                merge(id, "input_tokens", &mut row.input_tokens, call.input_tokens)?;
                merge(
                    id,
                    "output_tokens",
                    &mut row.output_tokens,
                    call.output_tokens,
                )?;
                merge(id, "cache_read", &mut row.cache_read, call.cache_read)?;
                merge(id, "cache_write", &mut row.cache_write, call.cache_write)?;
                merge(id, "cost_usd", &mut row.cost_usd, call.cost_usd)?;
            }
        } else {
            all_usage = false;
            missing.push(format!("attempt {attempts}: missing usage"));
        }
        if cost.decisions_complete == Some(false) {
            all_decisions = false;
            missing.push(format!("attempt {attempts}: partial effort"));
        }
        if let Some(reference) = &cost.zero_evidence {
            if !cost.decisions.as_ref().is_some_and(Vec::is_empty)
                || reference.trim().is_empty()
                || super::outcome::ci_evidence(reference)
            {
                return Err("zero effort receipt requires an explicit empty list".into());
            }
        }
        if let Some(asks) = &cost.decisions {
            if asks.is_empty() {
                known.interventions = Some(0);
                known.human_minutes = Some(0.0);
                known.wait_minutes = Some(0.0);
            }
            for ask in asks {
                let id = ask.id.as_str();
                validate(id, &ask.evidence)?;
                if super::outcome::ci_evidence(&ask.evidence) {
                    return Err("CI does not measure human effort".into());
                }
                let row = decisions.entry(id).or_default();
                row.id.clone_from(&ask.id);
                row.evidence.insert(ask.evidence.clone());
                merge(id, "activity", &mut row.activity, ask.activity.clone())?;
                merge(
                    id,
                    "human_minutes",
                    &mut row.human_minutes,
                    ask.human_minutes,
                )?;
                merge(id, "wait_minutes", &mut row.wait_minutes, ask.wait_minutes)?;
            }
        } else {
            all_decisions = false;
            missing.push(format!("attempt {attempts}: missing decisions"));
        }
    }
    if attempts == 0 {
        missing.push("no attempts".into());
        all_usage = false;
        all_decisions = false;
    }
    if !decisions.is_empty() {
        known.interventions =
            Some(u64::try_from(decisions.len()).map_err(|_| "too many decisions")?);
    }
    Ok(Summary {
        interventions: known.interventions.filter(|_| all_decisions),
        human_minutes: total(
            "human_minutes",
            decisions.iter().map(|(&id, d)| (id, d.human_minutes)),
            add_amount,
            all_decisions,
            &mut known.human_minutes,
            &mut missing,
        )?,
        wait_minutes: total(
            "wait_minutes",
            decisions.iter().map(|(&id, d)| (id, d.wait_minutes)),
            add_amount,
            all_decisions,
            &mut known.wait_minutes,
            &mut missing,
        )?,
        input_tokens: total(
            "input_tokens",
            usage.iter().map(|(&id, u)| (id, u.input_tokens)),
            u64::checked_add,
            all_usage,
            &mut known.input_tokens,
            &mut missing,
        )?,
        output_tokens: total(
            "output_tokens",
            usage.iter().map(|(&id, u)| (id, u.output_tokens)),
            u64::checked_add,
            all_usage,
            &mut known.output_tokens,
            &mut missing,
        )?,
        cost_usd: total(
            "cost_usd",
            usage.iter().map(|(&id, u)| (id, u.cost_usd)),
            add_amount,
            all_usage,
            &mut known.cost_usd,
            &mut missing,
        )?,
        known,
        missing,
        usage: usage.into_values().collect(),
        decisions: decisions.into_values().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn report(rows: Value) -> Result<Summary, String> {
        let costs = serde_json::from_value::<Vec<Cost>>(rows).unwrap();
        summarize(costs.iter())
    }

    fn native() -> Value {
        json!({
            "at":"2027-01-01T00:00:00Z", "id":"response-1", "model":"m", "subagent":"child",
            "usage":{"input":12,"output":3,"cache_read":90,"cache_write":2}
        })
    }

    #[test]
    fn keep_call_and_billing_share_one_id_without_charging_cached_input_twice() {
        let single = report(json!([{"usage":[native()]}])).unwrap();
        assert_eq!(
            (single.input_tokens, single.output_tokens),
            (Some(12), Some(3))
        );
        assert_eq!(single.cost_usd, None);
        let mut bill =
            json!({"id":"response-1","input_tokens":12,"cost_usd":0.25,"evidence":"bill"});
        let both = report(json!([{"usage":[native(),bill]}])).unwrap();
        assert_eq!((both.input_tokens, both.cost_usd), (Some(12), Some(0.25)));
        let row = &both.usage[0];
        assert_eq!((row.cache_read, row.cache_write), (Some(90), Some(2)));
        assert!(row.evidence.contains("usage:response-1") && row.evidence.contains("bill"));
        bill["input_tokens"] = json!(102);
        assert!(report(json!([{"usage":[bill,native()]}]))
            .unwrap_err()
            .contains("input_tokens"));
        let mut unknown = native();
        unknown["usage"] = Value::Null;
        assert_eq!(
            report(json!([{"usage":[unknown]}])).unwrap().input_tokens,
            None
        );
    }

    #[test]
    fn check_every_native_call_even_when_its_id_was_already_seen() {
        let cutoff = "2027-01-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let check = |row| {
            let cost: Cost = serde_json::from_value(json!({"usage":[native(),row]})).unwrap();
            assert_eq!(cost.ids(), [("usage", "response-1")]);
            cost.check_context("m", cutoff)
        };
        let mut row = native();
        row["at"] = json!("2027-01-01T08:00:00+08:00");
        check(row.clone()).unwrap();
        row["at"] = json!("2027-01-01T00:00:01Z");
        assert!(check(row.clone()).unwrap_err().contains("as_of"));
        row["at"] = json!("yesterday");
        assert!(check(row).is_err());
        let mut row = native();
        row["model"] = json!("other");
        assert!(check(row.clone()).unwrap_err().contains("model"));
        row.as_object_mut().unwrap().remove("model");
        assert!(check(row).unwrap_err().contains("model"));
    }

    #[test]
    fn retry_includes_the_failed_call_once_and_reminders_are_one_intervention() {
        let rows = json!([
            {"usage":[{"id":"failed","input_tokens":12,"cost_usd":0.25,"evidence":"child"}],
             "decisions":[{"id":"A","human_minutes":1.5,"wait_minutes":9,"evidence":"request"}]},
            {"usage":[{"id":"failed","input_tokens":12,"output_tokens":1,"evidence":"parent"},
                      {"id":"retry","input_tokens":3,"output_tokens":2,"cost_usd":0.5,"evidence":"run"}],
             "decisions":[{"id":"A","human_minutes":1.5,"wait_minutes":9,"evidence":"reminder"}]}
        ]);
        let summary = report(rows).unwrap();
        assert_eq!(
            (summary.input_tokens, summary.output_tokens),
            (Some(15), Some(3))
        );
        assert_eq!(summary.cost_usd, Some(0.75));
        assert_eq!(summary.interventions, Some(1));
        assert_eq!(
            (summary.human_minutes, summary.wait_minutes),
            (Some(1.5), Some(9.0))
        );
        assert!(summary.missing.is_empty());
        let out = serde_json::to_value(summary).unwrap();
        assert_eq!(out["usage"][0]["evidence"], json!(["child", "parent"]));
        assert_eq!(
            out["decisions"][0]["evidence"],
            json!(["reminder", "request"])
        );
    }

    #[test]
    fn missing_lists_and_fields_do_not_erase_other_measurements_or_imply_zero() {
        let blank = report(json!([{"usage":[], "decisions":[]}])).unwrap();
        assert_eq!((blank.interventions, blank.cost_usd), (Some(0), Some(0.0)));
        for rows in [
            json!([]),
            json!([{}]),
            json!([{"usage":null,"decisions":null}]),
        ] {
            let unknown = report(rows).unwrap();
            assert_eq!(
                (unknown.interventions, unknown.known.cost_usd),
                (None, None)
            );
            assert!(!unknown.missing.is_empty());
        }
        let mixed = report(json!([
            {"usage":[{"id":"a","input_tokens":7,"cost_usd":0.25,"evidence":"log"}],
             "decisions":[{"id":"approval","human_minutes":3,"evidence":"inbox"}]},
            {"usage":[{"id":"b","input_tokens":2,"cost_usd":null,"evidence":"log"}]}
        ]))
        .unwrap();
        assert_eq!((mixed.input_tokens, mixed.output_tokens), (Some(9), None));
        assert_eq!((mixed.cost_usd, mixed.known.cost_usd), (None, Some(0.25)));
        assert_eq!(
            (mixed.interventions, mixed.known.interventions),
            (None, Some(1))
        );
        assert_eq!(
            (mixed.human_minutes, mixed.known.human_minutes),
            (None, Some(3.0))
        );
        assert!(mixed
            .missing
            .contains(&"attempt 2: missing decisions".to_string()));
        assert!(mixed.missing.contains(&"b: missing cost_usd".to_string()));
    }

    #[test]
    fn ids_are_scoped_by_kind_and_conflicts_fail_even_with_missing_lists() {
        let mut cost: Cost = serde_json::from_value(json!({
            "usage":[{"id":"x","input_tokens":1,"evidence":"A"},
                     {"id":"x","input_tokens":2,"evidence":"B"}],
            "decisions":[{"id":"x","wait_minutes":0,"evidence":"C"},
                         {"id":"x","wait_minutes":1,"evidence":"D"}]
        }))
        .unwrap();
        assert_eq!(cost.ids(), [("decisions", "x"), ("usage", "x")]);
        assert!(summarize([&cost].into_iter())
            .unwrap_err()
            .contains("input_tokens"));
        cost.usage = None;
        assert!(summarize([&cost].into_iter())
            .unwrap_err()
            .contains("wait_minutes"));
    }

    #[test]
    fn refuse_invalid_measurements_missing_evidence_and_overflows() {
        for row in [
            json!({"usage":[{"id":" x","evidence":"log"}]}),
            json!({"decisions":[{"id":"x","evidence":" "}]}),
            json!({"decisions":[{"id":"x","human_minutes":-0.5,"evidence":"log"}]}),
            json!({"usage":[{"id":"x","input_tokens":u64::MAX,"evidence":"log"},
                            {"id":"y","input_tokens":1,"evidence":"log"}]}),
        ] {
            assert!(report(json!([row])).is_err());
        }
        assert!(add_amount(f64::MAX, f64::MAX).is_none());
        assert!(add_amount(0., f64::NAN).is_none());
        assert!(add_amount(0., f64::INFINITY).is_none());
        assert!(serde_json::from_value::<Cost>(
            json!({"usage":[{"id":"x","evidence":"e","tokens":1}]})
        )
        .is_err());
    }
}
