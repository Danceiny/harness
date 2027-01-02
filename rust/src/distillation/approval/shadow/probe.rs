//! A command can suggest a specific fact to verify even before the first
//! example. A contrary outcome retires that suggestion for the project.
//! This is advice for an agent's read-only check, never a gate or a grant.
use super::{example, family, field, Example, Features, WEEK, WINDOW};
use crate::auth;
use serde_json::{json, Value};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Probe {
    Input,
    Proof,
}

impl Probe {
    // Lexical clues only. A data block can also be an executable script.
    // Never infer a sandbox, destination or completed action from its text.
    fn read(scope: &str, command: &str) -> Option<Self> {
        if scope.starts_with("protected-push:")
            && command
                .split_once("<<")
                .is_some_and(|(_, tail)| !tail.starts_with('<') && tail.contains('\n'))
        {
            return Some(Self::Input);
        }
        if scope.starts_with("pull-request-merge:") && command.contains("prove") {
            for part in auth::read(command, "") {
                if part.name() == "harness" && part.args().first().is_some_and(|s| s == "prove") {
                    let Some(i) = part.args().iter().position(|s| s == "--") else {
                        continue;
                    };
                    let words = &part.args()[i + 1..];
                    if words.iter().all(|w| !w.contains(char::is_whitespace))
                        && auth::pinned_merge(&words.join(" "))
                    {
                        return Some(Self::Proof);
                    }
                }
            }
        }
        None
    }

    pub(super) fn filing(row: &Value, x: Features) -> Option<Self> {
        if !x.hook {
            return None;
        }
        Self::read(family(field(row, "scope")), field(row, "command"))
    }

    fn advice(self) -> &'static str {
        match self {
            Self::Input => "Check whether the push is test data in an input block or an actual write. Verify the repository and remote before filing. Any real write still needs authorization.",
            Self::Proof => "Check the PR state and exact head before requesting a proof run. If already merged, verify the result without a second merge. An earlier receipt gives no permission.",
        }
    }
}

// A full 30-second observation window must have ended strictly before
// prediction. Even a pending request is then a known non-rapid withdrawal.
// Any counterexample wins over positive examples with the same timestamp.
fn contradicts(probe: Probe, r: &Example, at: i64) -> bool {
    r.probe == Some(probe) && r.opened + WINDOW < at && r.opened + WEEK > at && !r.withdrawn
}

pub(in crate::distillation::approval) fn advice(
    rows: &[Value],
    now: i64,
    decision: &auth::Decision,
    command: &str,
) -> Option<&'static str> {
    if decision.action != auth::ASK
        || decision.scenario != auth::SHARED_CHANGE
        || decision.level != "scenario"
        || decision.freeze.is_some()
        || !decision.remote.is_empty()
        || std::env::var_os("HARNESS_TEAM_ASSIST").is_some()
        || !matches!(
            decision.rule.as_str(),
            "shared-change.protected-push" | "shared-change.pull-request-merge"
        )
    {
        return None;
    }
    let probe = Probe::read(&decision.scope, command)?;
    if rows.iter().any(|r| {
        r["scenario"] == decision.scenario
            && family(field(r, "scope")) == family(&decision.scope)
            && super::super::first(r)["state"] == "denied"
    }) {
        return None;
    }
    let mut prior = rows.iter().filter_map(|r| {
        let features = Features::read(r)?;
        let mut row = example(r, features, now)?;
        if row.opened + WEEK <= now || row.withdrawn {
            return None;
        }
        row.probe = Probe::filing(r, features);
        Some(row)
    });
    (!prior.any(|r| contradicts(probe, &r, now))).then(|| probe.advice())
}

#[derive(Default)]
pub(super) struct Trial {
    total: usize,
    positives: usize,
    retired: usize,
    retired_positives: usize,
    picked: usize,
    hit: usize,
}

impl Trial {
    pub(super) fn observe(&mut self, r: &Example, project: &[Example], at: i64) {
        self.total += 1;
        self.positives += usize::from(r.withdrawn);
        let Some(probe) = r.probe else { return };
        let start = project.partition_point(|p| p.opened + WEEK <= at);
        let end = project.partition_point(|p| p.opened + WINDOW < at);
        if project[start..end]
            .iter()
            .any(|p| contradicts(probe, p, at))
        {
            self.retired += 1;
            self.retired_positives += usize::from(r.withdrawn);
        } else {
            self.picked += 1;
            self.hit += usize::from(r.withdrawn);
        }
    }

    pub(super) fn report(&self) -> Value {
        json!({"total":self.total, "positives":self.positives, "picked":self.picked, "hit":self.hit,
            "false_positive":self.picked-self.hit,"missed":self.positives-self.hit,
            "suppressed_by_counterexample":self.retired,"suppressed_positives":self.retired_positives})
    }
}
