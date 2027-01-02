//! A capability is observed only when an attempt records the version it used.
//! Count affected deliveries once, even when several attempts used the same tool.
use super::Delivery;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Use {
    id: String,
    version: String,
    pub(super) evidence: String,
}

impl Use {
    pub(super) fn validate(&self) -> Result<(), String> {
        for text in [&self.id, &self.version, &self.evidence] {
            super::check(text)?;
            if ["unknown", "unspecified", "?"]
                .iter()
                .any(|s| text.eq_ignore_ascii_case(s))
            {
                return Err("capability use requires a known id, version and evidence".into());
            }
        }
        if super::outcome::ci_evidence(&self.evidence) {
            return Err("CI cannot stand in for a capability use receipt".into());
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub(super) struct Version {
    id: String,
    version: String,
}

#[derive(Serialize)]
struct Coverage {
    #[serde(flatten)]
    version: Version,
    deliveries: BTreeSet<String>,
}

#[derive(Serialize)]
pub(super) struct Inventory {
    capabilities: Vec<Coverage>,
    pub(super) capabilities_unknown: usize,
    #[serde(skip)]
    cases: BTreeMap<String, BTreeSet<Version>>,
}

impl Inventory {
    pub(super) fn new(rows: &[&Delivery]) -> Self {
        let mut observed = BTreeMap::<Version, BTreeSet<String>>::new();
        let mut cases = BTreeMap::new();
        let mut capabilities_unknown = 0;
        for row in rows {
            let mut versions = BTreeSet::new();
            let mut complete = true;
            for attempt in &row.attempts {
                let Some(uses) = &attempt.capabilities else {
                    complete = false;
                    continue;
                };
                for used in uses {
                    versions.insert(Version {
                        id: used.id.clone(),
                        version: used.version.clone(),
                    });
                }
            }
            for version in &versions {
                observed
                    .entry(version.clone())
                    .or_default()
                    .insert(row.id.clone());
            }
            if !complete {
                capabilities_unknown += 1;
            } else if let Some(case) = &row.case {
                cases.insert(case.clone(), versions);
            }
        }
        let capabilities = observed
            .into_iter()
            .map(|(version, deliveries)| Coverage {
                version,
                deliveries,
            })
            .collect();
        Self {
            capabilities,
            capabilities_unknown,
            cases,
        }
    }

    pub(super) fn line(&self) -> String {
        self.capabilities
            .iter()
            .map(|c| {
                format!(
                    " {}@{}={}",
                    c.version.id,
                    c.version.version,
                    c.deliveries.len()
                )
            })
            .collect()
    }

    /// Compare within each case. Existing tools may differ between cases.
    /// An upgrade can replace the old version; dropping an unrelated tool
    /// or changing the intervention halfway through confounds the comparison.
    pub(super) fn intervention(
        &self,
        repeat: &Self,
        candidate: &Self,
    ) -> Result<BTreeSet<Version>, &'static str> {
        if self.cases != repeat.cases {
            return Err("unstable_baseline_capabilities");
        }
        let mut intervention = None;
        for (case, before) in &self.cases {
            let after = candidate.cases.get(case).ok_or("unmatched_cases")?;
            let added: BTreeSet<_> = after.difference(before).cloned().collect();
            if added.is_empty() {
                return Err("missing_intervention");
            }
            let removed: BTreeSet<_> = before.difference(after).collect();
            if removed.iter().any(|v| !added.iter().any(|a| a.id == v.id)) {
                return Err("unrelated_capability_removed");
            }
            let change = (added, removed);
            if intervention
                .as_ref()
                .is_some_and(|previous| previous != &change)
            {
                return Err("inconsistent_intervention");
            }
            intervention = Some(change);
        }
        intervention
            .map(|(added, _)| added)
            .ok_or("missing_intervention")
    }
}
