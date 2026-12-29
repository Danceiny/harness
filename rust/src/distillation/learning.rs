//! Project-local learning from authorized exploration records. The archive owns
//! text, identity and source authentication. This layer keeps only references,
//! comparisons of opaque item IDs and the lineage of each advisory version.
use super::evaluation::Rule;
use crate::util::digest;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Coverage {
    pub(super) expected: Vec<String>,
    pub(super) observed: Vec<String>,
    /// An independent verifier attests that resolving this missing item
    /// would not change the decision. Omission is conservative.
    #[serde(default)]
    pub(super) gap_irrelevant: bool,
    pub(super) valid_until: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Feedback {
    pub(super) adopted: bool,
    pub(super) checked: bool,
    pub(super) corrected: bool,
    pub(super) major_miss: bool,
    pub(super) latency_ms: u64,
    pub(super) outcome_root: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Candidate {
    pub(super) version: String,
    pub(super) parent: Option<String>,
    pub(super) rule: Rule,
    pub(super) roots: Vec<String>,
    pub(super) valid_until: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Library {
    tasks: BTreeMap<String, Task>,
    withdrawn: BTreeSet<String>,
    releases: BTreeMap<String, Release>,
    heads: BTreeMap<String, Head>,
    uses: BTreeMap<String, Use>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Use {
    task: String,
    version: String,
    recorded_at: i64,
    feedback: Feedback,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Task {
    questions: BTreeMap<String, String>,
    observations: BTreeMap<String, Observation>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Observation {
    root: String,
    expected: BTreeSet<String>,
    observed: BTreeSet<String>,
    #[serde(default)]
    gap_irrelevant: bool,
    valid_until: i64,
    available_at: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Head {
    generation: u64,
    current: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Release {
    scope: String,
    task: String,
    candidate: Candidate,
    evaluation: String,
    evaluation_roots: BTreeSet<String>,
    binding: String,
    published_at: i64,
    retired: Option<Retirement>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Retirement {
    Withdrawn,
    Contaminated,
    Superseded,
    Rollback,
    MajorMiss,
}

// A fact is limited to a single decision. A new observation can fill a gap
// only when it actually covers every item from the earlier observation.
enum Finding<'a> {
    Unknown,
    Conflict,
    Supported {
        version: String,
        record: &'a Observation,
        roots: BTreeSet<String>,
        valid_until: i64,
    },
}

fn key(value: impl Serialize) -> String {
    digest(
        &serde_json::to_string(&value).expect("serializable learning record"),
        40,
    )
}

fn checked_set(ids: Vec<String>) -> Result<BTreeSet<String>, String> {
    let mut set = BTreeSet::new();
    for id in ids {
        if id.trim().is_empty() || !set.insert(digest(&id, 40)) {
            return Err("an item identifier is empty or repeated".into());
        }
    }
    Ok(set)
}

impl Task {
    fn fact_version(&self, now: i64) -> Option<String> {
        match self.finding(now) {
            Finding::Supported { record, .. } => Some(key((
                &record.expected,
                &record.observed,
                record.gap_irrelevant,
            ))),
            _ => None,
        }
    }

    fn finding(&self, now: i64) -> Finding<'_> {
        let questions: BTreeSet<_> = self.questions.values().collect();
        let available: Vec<_> = self
            .observations
            .iter()
            .filter(|(_, record)| {
                record.available_at <= now
                    && now < record.valid_until
                    && !questions.contains(&record.root)
            })
            .collect();
        let Some(&(_, largest)) = available
            .iter()
            .max_by_key(|(_, record)| record.observed.len())
        else {
            return Finding::Unknown;
        };
        if available.iter().any(|(_, record)| {
            record.expected != largest.expected
                || !record.observed.is_subset(&largest.observed)
                || (record.observed == largest.observed
                    && record.gap_irrelevant != largest.gap_irrelevant)
        }) {
            return Finding::Conflict;
        }
        // A partial receipt is not evidence for the full result. Bind only
        // observations that independently support the most complete fact.
        let support: Vec<_> = available
            .into_iter()
            .filter(|(_, record)| record.observed == largest.observed)
            .collect();
        Finding::Supported {
            version: key(&support),
            record: largest,
            roots: support
                .iter()
                .map(|(_, record)| record.root.clone())
                .collect(),
            valid_until: support
                .iter()
                .map(|(_, record)| record.valid_until)
                .min()
                .unwrap(),
        }
    }
}

impl Library {
    pub(super) fn roots(&self) -> BTreeSet<String> {
        self.tasks
            .values()
            .flat_map(|task| {
                task.questions
                    .values()
                    .cloned()
                    .chain(task.observations.values().map(|record| record.root.clone()))
            })
            .collect()
    }

    fn check_input(
        &self,
        scope: &str,
        decision: &str,
        root: &str,
        event: &str,
    ) -> Result<(), String> {
        if [scope, decision, root, event]
            .iter()
            .any(|id| id.trim().is_empty())
            || self.withdrawn.contains(root)
        {
            return Err("missing or withdrawn exploration source".into());
        }
        Ok(())
    }

    pub(super) fn question(
        &mut self,
        scope: &str,
        decision: &str,
        root: &str,
        event: &str,
    ) -> Result<(), String> {
        self.check_input(scope, decision, root, event)?;
        let task_id = key((scope, decision));
        let task = self.tasks.entry(task_id.clone()).or_default();
        if task.observations.contains_key(event)
            || task
                .questions
                .get(event)
                .is_some_and(|stored| stored != root)
        {
            return Err("question conflicts with an existing event".into());
        }
        if task.questions.insert(event.into(), root.into()).is_some() {
            return Ok(());
        }
        let overlaps = task.observations.values().any(|record| record.root == root);
        self.retire_if(|release| {
            if release.evaluation_roots.contains(root) {
                Some(Retirement::Contaminated)
            } else if release.task == task_id
                && release.candidate.roots.iter().any(|r| r == root)
                && overlaps
            {
                Some(Retirement::Superseded)
            } else {
                None
            }
        });
        Ok(())
    }

    pub(super) fn evidence(
        &mut self,
        scope: &str,
        decision: &str,
        root: &str,
        event: &str,
        evidence: Coverage,
        now: i64,
    ) -> Result<(), String> {
        self.check_input(scope, decision, root, event)?;
        let expected = checked_set(evidence.expected)?;
        let observed = checked_set(evidence.observed)?;
        if evidence.valid_until <= now
            || expected.is_empty()
            || !observed.is_subset(&expected)
            || (evidence.gap_irrelevant && expected == observed)
        {
            return Err("expired or inconsistent coverage evidence".into());
        }
        let task_id = key((scope, decision));
        let task = self.tasks.entry(task_id.clone()).or_default();
        let previous = task.observations.get(event);
        let record = Observation {
            root: root.into(),
            expected,
            observed,
            gap_irrelevant: evidence.gap_irrelevant,
            valid_until: evidence.valid_until,
            available_at: previous.map_or(now, |old| old.available_at),
        };
        if task.questions.contains_key(event) || previous.is_some_and(|old| old != &record) {
            return Err("evidence conflicts with an existing event".into());
        }
        if previous.is_some() {
            return Ok(());
        }
        let before = task.fact_version(now);
        task.observations.insert(event.into(), record);
        let changed = before != task.fact_version(now);
        self.retire_if(|release| {
            if release.evaluation_roots.contains(root) {
                Some(Retirement::Contaminated)
            } else if release.task == task_id && changed {
                Some(Retirement::Superseded)
            } else {
                None
            }
        });
        Ok(())
    }

    pub(super) fn memory(&self, scope: &str, decision: &str, now: i64) -> Value {
        let task = self.tasks.get(&key((scope, decision)));
        let questions = task.map_or(0, |task| task.questions.len());
        let (status, version) = match task.map(|task| task.finding(now)) {
            Some(Finding::Supported {
                version, record, ..
            }) => {
                let complete = record.observed == record.expected;
                (
                    if complete { "complete" } else { "incomplete" },
                    Some(version),
                )
            }
            Some(Finding::Conflict) => ("conflict", None),
            _ if questions > 0 => ("pending", None),
            _ => ("unknown", None),
        };
        json!({"questions": questions, "status": status, "version": version})
    }

    /// Return only the supported version, scoped to this decision. A
    /// question and a conflicting pair of receipts both yield no fact.
    pub(super) fn knowledge(&self, scope: &str, decision: &str, now: i64) -> Option<Value> {
        let task = self.tasks.get(&key((scope, decision)))?;
        let Finding::Supported {
            version,
            record,
            valid_until,
            ..
        } = task.finding(now)
        else {
            return None;
        };
        let missing: Vec<_> = record.expected.difference(&record.observed).collect();
        Some(
            json!({"version":version, "scope":scope, "decision":decision,
                    "observed":record.observed, "missing":missing, "valid_until":valid_until,
                    "gap_irrelevant":record.gap_irrelevant}),
        )
    }

    pub(super) fn candidate(&self, scope: &str, decision: &str, now: i64) -> Option<Candidate> {
        let id = key((scope, decision));
        let task = self.tasks.get(&id)?;
        if task.questions.is_empty() {
            return None;
        }
        let Finding::Supported {
            version: fact,
            record,
            mut roots,
            valid_until,
            ..
        } = task.finding(now)
        else {
            return None;
        };
        roots.extend(task.questions.values().cloned());
        if !roots.is_disjoint(&self.withdrawn) {
            return None;
        }
        let parent = self.active(scope, now).map(|active| active.version);
        let generation = self.heads.get(scope).map_or(0, |head| head.generation);
        // A verified counterexample changes the proposed behavior. The
        // parent keeps serving until the new branch wins a separate replay.
        let rule = if record.gap_irrelevant {
            Rule::CheckMaterialCoverage
        } else {
            Rule::CheckCoverage
        };
        let version = key((
            "coverage-advice-v1",
            id,
            &task.questions,
            fact,
            &roots,
            valid_until,
            rule,
            &parent,
            generation,
        ));
        Some(Candidate {
            version,
            parent,
            rule,
            roots: roots.into_iter().collect(),
            valid_until,
        })
    }

    fn usable(&self, scope: &str, version: &str, now: i64) -> Option<&Release> {
        let release = self.releases.get(version)?;
        let candidate = &release.candidate;
        if release.scope != scope
            || release.retired.is_some()
            || release.published_at > now
            || release.binding
                != key((
                    scope,
                    &release.task,
                    candidate,
                    &release.evaluation,
                    &release.evaluation_roots,
                ))
            || !matches!(
                candidate.rule,
                Rule::CheckCoverage | Rule::CheckMaterialCoverage
            )
            || candidate.version != version
            || now >= candidate.valid_until
            || candidate.roots.iter().any(|r| self.withdrawn.contains(r))
            || !release.evaluation_roots.is_disjoint(&self.withdrawn)
        {
            return None;
        }
        Some(release)
    }

    pub(super) fn active(&self, scope: &str, now: i64) -> Option<Candidate> {
        let version = self.heads.get(scope)?.current.as_deref()?;
        Some(self.usable(scope, version, now)?.candidate.clone())
    }

    /// Called by the verifier's adapter only after it has accepted the
    /// identified evaluation. Reconstruct the candidate inside the write
    /// transaction so an old verdict cannot switch a new or rolled-back head.
    pub(super) fn publish(
        &mut self,
        scope: &str,
        decision: &str,
        version: &str,
        evaluation: &str,
        evaluation_roots: &[String],
        now: i64,
    ) -> Result<(), String> {
        let candidate = self
            .candidate(scope, decision, now)
            .filter(|draft| draft.version == version)
            .ok_or("candidate or baseline changed")?;
        let roots: BTreeSet<_> = evaluation_roots.iter().cloned().collect();
        if evaluation.trim().is_empty()
            || roots.is_empty()
            || roots.iter().any(|r| r.trim().is_empty())
            || !roots.is_disjoint(&self.withdrawn)
            || !roots.is_disjoint(&self.roots())
            || self.releases.values().any(|release| {
                release.evaluation == evaluation || !release.evaluation_roots.is_disjoint(&roots)
            })
        {
            return Err("evaluation sources are missing, reused or no longer independent".into());
        }
        let task = key((scope, decision));
        let binding = key((scope, &task, &candidate, evaluation, &roots));
        self.releases.insert(
            version.into(),
            Release {
                scope: scope.into(),
                task,
                binding,
                candidate,
                evaluation: evaluation.into(),
                evaluation_roots: roots,
                published_at: now,
                retired: None,
            },
        );
        self.switch(scope, Some(version.into()));
        Ok(())
    }

    fn switch(&mut self, scope: &str, version: Option<String>) {
        let head = self.heads.entry(scope.into()).or_default();
        head.generation += 1;
        head.current = version;
    }

    pub(super) fn recall(
        &self,
        scope: &str,
        complete: bool,
        can_check: bool,
        gap_irrelevant: bool,
        now: i64,
    ) -> Option<Value> {
        let candidate = self.active(scope, now)?;
        Some(
            json!({"version": candidate.version, "action": candidate.rule.decide(complete, can_check, gap_irrelevant)}),
        )
    }

    // Late links to an exploration source invalidate a previously independent
    // replay even if the linked event itself contains no detected question.
    pub(super) fn contaminate(&mut self, root: &str) {
        self.retire_if(|release| {
            release
                .evaluation_roots
                .contains(root)
                .then_some(Retirement::Contaminated)
        });
    }

    fn retire_if(&mut self, reason: impl Fn(&Release) -> Option<Retirement>) -> usize {
        let mut count = 0;
        for (version, release) in &mut self.releases {
            if release.retired.is_some() {
                continue;
            }
            if let Some(reason) = reason(release) {
                release.retired = Some(reason);
                count += 1;
                if let Some(head) = self.heads.get_mut(&release.scope) {
                    if head.current.as_ref() == Some(version) {
                        head.current = None;
                        head.generation += 1;
                    }
                }
            }
        }
        count
    }

    /// Block the origin before discarding affected material. Descendants
    /// retain the original root, including paraphrases and evaluator cases.
    pub(super) fn revoke(&mut self, root: &str) -> usize {
        self.withdrawn.insert(root.to_owned());
        for task in self.tasks.values_mut() {
            task.questions.retain(|_, origin| origin != root);
            task.observations.retain(|_, record| record.root != root);
        }
        self.uses
            .retain(|_, usage| usage.feedback.outcome_root != root);
        self.retire_if(|release| {
            (release.candidate.roots.iter().any(|r| r == root)
                || release.evaluation_roots.contains(root))
            .then_some(Retirement::Withdrawn)
        })
    }

    pub(super) fn rollback(
        &mut self,
        scope: &str,
        version: &str,
        now: i64,
    ) -> Result<Option<String>, String> {
        self.restore(scope, version, now, Retirement::Rollback)
    }

    fn restore(
        &mut self,
        scope: &str,
        version: &str,
        now: i64,
        reason: Retirement,
    ) -> Result<Option<String>, String> {
        if self
            .heads
            .get(scope)
            .and_then(|head| head.current.as_deref())
            != Some(version)
        {
            return Err("rollback target is no longer current".into());
        }
        let parent = self
            .releases
            .get(version)
            .ok_or("missing release")?
            .candidate
            .parent
            .clone()
            .filter(|prior| self.usable(scope, prior, now).is_some());
        self.releases.get_mut(version).unwrap().retired = Some(reason);
        self.switch(scope, parent.clone());
        Ok(parent)
    }

    pub(super) fn feedback(
        &mut self,
        scope: &str,
        decision: &str,
        version: &str,
        feedback: Feedback,
        now: i64,
    ) -> Result<(), String> {
        self.check_input(scope, decision, &feedback.outcome_root, version)?;
        let id = key((scope, decision, version, &feedback.outcome_root));
        if let Some(old) = self.uses.get(&id) {
            return if old.feedback == feedback {
                Ok(())
            } else {
                Err("conflicting feedback".into())
            };
        }
        if self.active(scope, now).as_ref().map(|c| c.version.as_str()) != Some(version) {
            return Err("feedback does not match the current advisory version".into());
        }
        if feedback.major_miss {
            self.restore(scope, version, now, Retirement::MajorMiss)?;
        }
        self.uses.insert(
            id,
            Use {
                task: key((scope, decision)),
                version: version.into(),
                recorded_at: now,
                feedback,
            },
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests;
