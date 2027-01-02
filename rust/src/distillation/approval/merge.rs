//! An offline challenger, never consulted by the permission or notification path.
//! The hypothesis is deliberately falsifiable: a literal head pin predicts yes,
//! an explicit administrator override predicts no. A contrary prior answer to
//! that kind of merge in this project and repository suspends the hypothesis.
//! History-only forecasts stay visible, including their cold-start abstentions.
use super::{family, field, Case, Score};
use crate::{auth, github_sync, util};
use serde_json::{json, Value};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Pinned,
    Override,
}

fn classify(row: &Value) -> Option<Kind> {
    let command = field(row, "command");
    if row["scenario"] != "shared-change"
        || row["level"] != "scenario"
        || !matches!(field(row, "origin"), "declared" | "tripwire")
        || matches!(field(row, "project"), "" | "-")
        || field(row, "checkout").is_empty()
        || field(row, "task").trim().is_empty()
        || row.get("freeze").is_some()
        || row.get("assistance").is_some()
        || !auth::remote_of(row).is_empty()
        || command.len() > 300
    {
        return None;
    }
    let kind = if auth::pinned_merge(command) {
        Kind::Pinned
    } else if command
        .strip_suffix(" --admin")
        .is_some_and(auth::pinned_merge)
        || (command.contains(" --admin ")
            && auth::pinned_merge(&command.replacen(" --admin ", " ", 1)))
    {
        Kind::Override
    } else {
        return None;
    };
    // Declared scopes include the fingerprint suffix. Check it before
    // comparing the explicit repository in the command to the scope.
    let scope = field(row, "scope");
    let target = family(scope);
    let fingerprint = auth::fingerprint(command);
    if row["fingerprint"] != fingerprint
        || match field(row, "origin") {
            "declared" => scope != format!("{target}#{}", &fingerprint[..10]),
            _ => scope != target || row["rule"] != "shared-change.pull-request-merge",
        }
    {
        return None;
    }
    let probe = json!({"scenario":"shared-change","rule":"shared-change.pull-request-merge",
                       "command":command,"fingerprint":fingerprint,"scope":target});
    let (_, _, head) = github_sync::merge_target(&probe)?;
    head.map(|_| kind)
}

pub(super) struct Pilot {
    kinds: Vec<Option<Kind>>,
    rolling: Score,
    holdout: Score,
    matched: usize,
    challenged: usize,
}

impl Pilot {
    pub(super) fn new(data: &[Case<'_>]) -> Self {
        Self {
            kinds: data.iter().map(|c| classify(c.row)).collect(),
            rolling: Score::default(),
            holdout: Score::default(),
            matched: 0,
            challenged: 0,
        }
    }

    // A refusal of an ordinary merge challenges other ordinary merges. A
    // refusal of an explicit override is not a vote on ordinary merges.
    fn predict(
        &self,
        data: &[Case<'_>],
        i: usize,
        at: util::Moment,
        baseline: Option<bool>,
    ) -> Option<bool> {
        let Some(kind) = self.kinds[i] else {
            return baseline;
        };
        let expected = kind == Kind::Pinned;
        let row = data[i].row;
        for (prior, other) in data
            .iter()
            .zip(&self.kinds)
            .take_while(|(c, _)| c.answered < at)
        {
            if row["project"] != prior.row["project"]
                || row["scenario"] != prior.row["scenario"]
                || !family(field(row, "scope"))
                    .eq_ignore_ascii_case(family(field(prior.row, "scope")))
            {
                continue;
            }
            if (other == &Some(kind) && prior.yes != expected)
                || (other.is_none() && !prior.yes && expected)
            {
                return None;
            }
        }
        Some(expected)
    }

    pub(super) fn observe(
        &mut self,
        data: &[Case<'_>],
        i: usize,
        at: util::Moment,
        baseline: Option<bool>,
        holdout: bool,
    ) -> Option<bool> {
        let prediction = self.predict(data, i, at, baseline);
        if holdout {
            self.holdout.observe(prediction, data[i].yes);
        } else {
            self.matched += usize::from(self.kinds[i].is_some());
            self.challenged += usize::from(self.kinds[i].is_some() && prediction.is_none());
            self.rolling.observe(prediction, data[i].yes);
        }
        prediction
    }

    pub(super) fn report(&self, labels: usize, tested: usize, both_classes: bool) -> Value {
        json!({
            "version":1, "matched":self.matched, "challenged":self.challenged,
            "rolling":self.rolling, "holdout": self.holdout,
            "target_met":both_classes && self.holdout.correct==tested && self.rolling.correct==labels,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn record(cmd: &str) -> Value {
        json!({"command":cmd,"fingerprint":auth::fingerprint(cmd),"level":"scenario",
        "scenario":"shared-change","scope":"pull-request-merge:acme/shop","origin":"tripwire",
        "task":"T-one","checkout":"one","project":"demo","rule":"shared-change.pull-request-merge"})
    }
    #[test]
    fn only_one_explicit_matching_pinned_merge_can_seed_a_forecast() {
        let _home = crate::testutil::Home::new("merge-hypothesis-");
        let cmd = format!(
            "gh pr merge 8 -R acme/shop --squash --match-head-commit {}",
            "a".repeat(40)
        );
        assert!(classify(&record(&cmd)) == Some(Kind::Pinned));
        for changed in [
            cmd.replace("--squash", "--squash --admin"),
            cmd.replace("merge 8", "merge --admin 8"),
            format!("{cmd} --admin"),
        ] {
            assert!(classify(&record(&changed)) == Some(Kind::Override));
        }
        for wrong in [
            cmd.replace("acme/shop", "other/team"),
            cmd.replace(" -R acme/shop", ""),
            cmd.replace("merge 8", "merge 0"),
            format!("{cmd} && echo extra"),
            cmd.replace("--squash", "--squash --admin --admin"),
            format!("{cmd} --admin --admin"),
        ] {
            assert!(classify(&record(&wrong)).is_none());
        }
        for (key, bad) in [
            ("level", json!("red")),
            ("freeze", json!({})),
            ("origin", json!("native")),
            ("assistance", json!("external")),
            ("task", json!("")),
            ("fingerprint", json!("changed")),
        ] {
            let mut r = record(&cmd);
            r[key] = bad;
            assert!(classify(&r).is_none(), "{key}");
        }
        let mut declared = record(&cmd);
        declared["origin"] = json!("declared");
        assert!(classify(&declared).is_none());
        declared["scope"] = json!(format!(
            "pull-request-merge:acme/shop#{}",
            &auth::fingerprint(&cmd)[..10]
        ));
        assert!(classify(&declared) == Some(Kind::Pinned));
    }
}
