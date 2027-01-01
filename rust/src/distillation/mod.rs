//! Question distillation. The host only writes to the authorized local
//! outbox. All mutations of the organization archive are serialized.
pub(crate) mod approval;
mod archive;
mod capture;
mod evaluation;
mod insights;
mod learning;
mod local;
mod store;
pub(crate) use capture::capture;
pub(crate) use local::{advice, status};

/// Explicitly selected local history must also respect the engineer's pause.
pub(crate) fn permits_local_recall(project: &Project) -> bool {
    local::enabled(project) && !local::managed()
}

use crate::{commands, paths::Project, util};
use archive::{Archive, Event, Receipt};
use evaluation::{Round, Rule, Verdict};
use learning::{Coverage, Feedback, Library};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
};
use store::{Access, Client, Grant, Profile};

type Res<T> = std::result::Result<T, String>;

#[derive(Serialize, Deserialize)]
struct Group {
    scope: String,
    proposer: String,
}

#[derive(Serialize, Deserialize)]
struct Review {
    scope: String,
    decision: String,
    verifier: String,
    baseline: Rule,
    round: Round,
    verdict: Verdict,
}

// A shadow receives only the two cutoff features. It has no route back to a
// live task, the outbox or an external tool. The verifier supplies outcomes later.
#[derive(Serialize, Deserialize)]
struct Seal {
    version: String,
    root: String,
    complete: bool,
    can_check: bool,
    #[serde(default)]
    gap_irrelevant: bool,
    action: String,
    at: i64,
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    schema: u8,
    org: String,
    project: String,
    revision: String,
    archive: Archive,
    groups: BTreeMap<String, Group>,
    library: Library,
    reviews: BTreeMap<String, Review>,
    seals: BTreeMap<String, Seal>,
    denied: BTreeSet<String>,
    #[serde(skip)]
    dirty: bool,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Decisions,
    Ingest {
        event: Box<Event>,
    },
    Receipt {
        key: String,
    },
    Snapshot {
        decision: String,
        cutoff: i64,
        through: Option<String>,
    },
    Explore {
        decision: String,
        scope: String,
    },
    Evidence {
        decision: String,
        root: String,
        id: String,
        coverage: Coverage,
    },
    Memory {
        decision: String,
    },
    Knowledge {
        decision: String,
    },
    Candidate {
        decision: String,
    },
    Shadow {
        decision: String,
        version: String,
        root: String,
        complete: bool,
        can_check: bool,
        #[serde(default)]
        gap_irrelevant: bool,
    },
    Evaluate {
        decision: String,
        version: String,
        round: Round,
    },
    Publish {
        decision: String,
        version: String,
        digest: String,
    },
    Recall {
        scope: String,
        complete: bool,
        can_check: bool,
        #[serde(default)]
        gap_irrelevant: bool,
    },
    Feedback {
        scope: String,
        decision: String,
        version: String,
        feedback: Feedback,
    },
    Rollback {
        scope: String,
        version: String,
    },
    Withdraw {
        root: String,
    },
}

fn id(s: &str) -> Res<()> {
    if s.trim() != s || s.is_empty() || s.len() > 256 || s.chars().any(char::is_control) {
        return Err("invalid identifier".into());
    }
    Ok(())
}

fn check_root(grant: &Grant, root: &str) -> Res<()> {
    id(root)?;
    if !grant.allows(root) {
        return Err("source unavailable".into());
    }
    Ok(())
}

impl State {
    fn new(c: &Client) -> Self {
        Self {
            schema: 1,
            org: c.org.clone(),
            project: c.project.clone(),
            revision: c.revision.clone(),
            ..Self::default()
        }
    }

    fn revoke(&mut self, root: &str) -> usize {
        self.dirty = true;
        self.denied.insert(root.to_owned());
        self.archive.withdraw(root);
        self.seals.retain(|_, seal| seal.root != root);
        self.reviews
            .retain(|_, review| !review.round.cases.iter().any(|case| case.root == root));
        self.library.revoke(root)
    }

    fn scope(&self, decision: &str) -> Res<&str> {
        self.groups
            .get(decision)
            .map(|g| g.scope.as_str())
            .ok_or_else(|| "decision has not been assigned to exploration".into())
    }

    fn receive(&mut self, event: Event, grant: &Grant, now: i64) -> Res<Receipt> {
        check_root(grant, &event.root)?;
        id(&event.decision)?;
        let key = event.key();
        let receipt = self.archive.receive(event, now)?;
        self.dirty = true;
        if let Some(e) = self.archive.events().find(|e| e.key() == key) {
            if let Some(group) = self.groups.get(&e.decision) {
                self.library.contaminate(&e.root);
                if !e.questions().is_empty() {
                    self.library
                        .question(&group.scope, &e.decision, &e.root, &key)?;
                }
            }
        }
        Ok(receipt)
    }

    // Unassigned material stays quarantined. Membership must be selected
    // explicitly before a question can enter the shared exploration corpus.
    fn explore(
        &mut self,
        decision: String,
        scope: String,
        c: &Client,
        grant: &Grant,
    ) -> Res<Value> {
        grant.require("group")?;
        id(&decision)?;
        id(&scope)?;
        if self
            .groups
            .get(&decision)
            .is_some_and(|g| g.scope != scope || g.proposer != c.principal)
        {
            return Err("decision already assigned".into());
        }
        let mut found = false;
        for e in self.archive.events().filter(|e| e.decision == decision) {
            check_root(grant, &e.root)?;
            found = true;
            self.library.contaminate(&e.root);
            if !e.questions().is_empty() {
                self.library
                    .question(&scope, &decision, &e.root, &e.key())?;
            }
        }
        if !found {
            return Err("unknown decision".into());
        }
        // The incident identifier is the exploration decision. Aliases
        // discovered after publication invalidate the whole affected replay.
        for review in self.reviews.values() {
            for case in &review.round.cases {
                if case.incident == decision {
                    self.library.contaminate(&case.root);
                }
            }
        }
        self.groups.insert(
            decision,
            Group {
                scope,
                proposer: c.principal.clone(),
            },
        );
        self.dirty = true;
        Ok(json!({"assigned":true}))
    }

    fn excluded(&self) -> BTreeSet<String> {
        let mut roots = self.library.roots();
        roots.extend(self.denied.iter().cloned());
        roots.extend(self.groups.keys().cloned());
        roots.extend(
            self.archive
                .events()
                .filter(|e| self.groups.contains_key(&e.decision))
                .map(|e| e.root.clone()),
        );
        roots
    }

    fn compare(
        &self,
        decision: &str,
        version: &str,
        round: &Round,
        access: &Access,
        now: i64,
    ) -> Res<(Rule, Verdict)> {
        let scope = self.scope(decision)?;
        let draft = self
            .library
            .candidate(scope, decision, now)
            .filter(|v| v.version == version)
            .ok_or("candidate unavailable")?;
        let calibration = access
            .calibration
            .as_ref()
            .ok_or("independent calibration required")?;
        if calibration.min_groups != round.min_groups
            || calibration.min_gain != round.min_gain
            || calibration.repeats != round.repeats
        {
            return Err("calibration changed".into());
        }
        let old = self
            .library
            .active(scope, now)
            .map_or(Rule::Proceed, |v| v.rule);
        let verdict = evaluation::evaluate(round, version, draft.rule, old, &self.excluded());
        Ok((old, verdict))
    }

    fn run(
        &mut self,
        request: Request,
        c: &Client,
        grant: &Grant,
        access: &Access,
        now: i64,
    ) -> Res<Value> {
        use Request::*;
        match request {
            Ingest { event } => {
                grant.require("import")?;
                let mut event = *event;
                if !c.capture.contains(&event.kind)
                    || !capture::permitted(&event)
                    || event.observed_at > now
                    || event.available_at.is_some_and(|t| t > now)
                {
                    return Err("input not permitted".into());
                }
                event.host = c.host.clone();
                event.policy_rev = c.revision.clone();
                event.source_scope = util::digest(
                    &json!([c.device, event.source_scope, event.session]).to_string(),
                    40,
                );
                if event.observed_at <= 0 {
                    event.observed_at = now;
                }
                if event.message_id.is_empty() {
                    event.message_id = util::random_hex(16).map_err(|_| "source ID unavailable")?;
                    event.stable = false;
                }
                Ok(json!(self.receive(event, grant, now)?))
            }
            Receipt { key } => {
                grant.require("receipt")?;
                if !self
                    .archive
                    .events()
                    .any(|e| e.key() == key && grant.allows(&e.root))
                {
                    return Ok(Value::Null);
                }
                Ok(json!(self.archive.receipt(&key)))
            }
            Decisions => {
                grant.require("review")?;
                let visible: BTreeSet<_> = self
                    .archive
                    .events()
                    .filter(|e| {
                        grant.allows(&e.root)
                            && (e.kind != "evidence" || grant.roles.contains("read_evidence"))
                    })
                    .map(|e| e.decision.as_str())
                    .collect();
                Ok(json!({"decisions":visible}))
            }
            Snapshot {
                decision,
                cutoff,
                through,
            } => {
                grant.require("review")?;
                Ok(self.archive.snapshot_filtered(
                    &decision,
                    cutoff.min(now),
                    through.as_deref(),
                    |e| {
                        grant.allows(&e.root)
                            && (e.kind != "evidence" || grant.roles.contains("read_evidence"))
                    },
                ))
            }
            Explore { decision, scope } => self.explore(decision, scope, c, grant),
            Evidence {
                decision,
                root,
                id: message_id,
                coverage,
            } => {
                grant.require("attest")?;
                check_root(grant, &root)?;
                let scope = self.scope(&decision)?.to_string();
                if self
                    .archive
                    .events()
                    .any(|e| e.root == root && e.actor != "verifier")
                {
                    return Err("independent evidence required".into());
                }
                let event = Event {
                    host: c.host.clone(),
                    source_scope: c.principal.clone(),
                    message_id,
                    revision: "1".into(),
                    stable: true,
                    actor: "verifier".into(),
                    kind: "evidence".into(),
                    body: json!(coverage).to_string(),
                    decision: decision.clone(),
                    root: root.clone(),
                    policy_rev: c.revision.clone(),
                    observed_at: now,
                    ..Event::default()
                };
                let receipt = self.receive(event, grant, now)?;
                self.library.evidence(
                    &scope,
                    &decision,
                    &root,
                    &receipt.event_key,
                    coverage,
                    receipt.committed_at,
                )?;
                Ok(json!(receipt))
            }
            Memory { decision } => {
                grant.require("memory")?;
                let scope = self.scope(&decision)?;
                if self
                    .archive
                    .events()
                    .any(|e| e.decision == decision && !grant.allows(&e.root))
                {
                    return Err("memory unavailable".into());
                }
                Ok(self.library.memory(scope, &decision, now))
            }
            Knowledge { decision } => {
                grant.require("memory")?;
                grant.require("read_evidence")?;
                let scope = self.scope(&decision)?;
                if self
                    .archive
                    .events()
                    .any(|e| e.decision == decision && !grant.allows(&e.root))
                {
                    return Err("knowledge unavailable".into());
                }
                Ok(json!(self.library.knowledge(scope, &decision, now)))
            }
            Candidate { decision } => {
                grant.require("propose")?;
                let draft = self
                    .library
                    .candidate(self.scope(&decision)?, &decision, now);
                Ok(json!(draft.map(|d|json!({"version":d.version,"parent":d.parent,"rule":d.rule,"valid_until":d.valid_until}))))
            }
            Shadow {
                decision,
                version,
                root,
                complete,
                can_check,
                gap_irrelevant,
            } => {
                grant.require("shadow")?;
                check_root(grant, &root)?;
                let scope = self.scope(&decision)?;
                if self.groups[&decision].proposer == c.principal || self.excluded().contains(&root)
                {
                    return Err("shadow must be isolated".into());
                }
                let draft = self
                    .library
                    .candidate(scope, &decision, now)
                    .filter(|v| v.version == version)
                    .ok_or("candidate unavailable")?;
                let key = util::digest(&json!([version, root]).to_string(), 40);
                if self.seals.contains_key(&key) {
                    return Err("already sealed".into());
                }
                self.seals.insert(
                    key,
                    Seal {
                        version,
                        root,
                        complete,
                        can_check,
                        gap_irrelevant,
                        action: draft
                            .rule
                            .decide(complete, can_check, gap_irrelevant)
                            .into(),
                        at: now,
                    },
                );
                self.dirty = true;
                Ok(json!({"sealed":true}))
            }
            Evaluate {
                decision,
                version,
                mut round,
            } => {
                grant.require("verify")?;
                let scope = self.scope(&decision)?.to_string();
                if self.groups[&decision].proposer == c.principal {
                    return Err("independent verifier required".into());
                }
                if self.reviews.contains_key(&round.id) {
                    return Err("round already sealed".into());
                }
                for case in &mut round.cases {
                    check_root(grant, &case.root)?;
                    if self.denied.contains(&case.root) || case.cutoff.is_some_and(|at| at > now) {
                        return Err("case unavailable".into());
                    }
                    if let Some(shadow) = &mut case.shadow {
                        let key = util::digest(&json!([version, case.root]).to_string(), 40);
                        let seal = self.seals.get(&key).ok_or("no independent shadow seal")?;
                        if seal.complete != case.complete
                            || seal.can_check != case.can_check
                            || seal.gap_irrelevant != case.gap_irrelevant
                            || shadow.team_at > now
                            || shadow.candidate_digest != version
                        {
                            return Err("shadow inputs changed".into());
                        }
                        shadow.sealed_at = seal.at;
                        shadow.action = serde_json::from_value(json!(seal.action))
                            .map_err(|_| "invalid sealed action")?;
                    }
                }
                let (baseline, verdict) = self.compare(&decision, &version, &round, access, now)?;
                let answer = json!({"digest":verdict.digest,"passed":verdict.passed,"surpasses_team":verdict.surpasses_team,
                    "reasons":verdict.reasons,"groups":verdict.groups,"excluded_groups":verdict.excluded_groups,
                    "attempts":verdict.attempts,"gain":verdict.gain,"shadow_groups":verdict.shadow_groups,
                    "expert_groups":verdict.expert_groups, "paired_runs":verdict.paired_runs,
                    "baseline_correct":verdict.baseline_correct, "candidate_correct":verdict.candidate_correct,
                    "unscorable_groups":verdict.unscorable_groups,"unnecessary_asks":verdict.unnecessary_asks,
                    "early_insights":verdict.early_insights, "late_groups":verdict.late_groups,
                    "expert_wins":verdict.expert_wins,"expert_losses":verdict.expert_losses});
                self.reviews.insert(
                    round.id.clone(),
                    Review {
                        scope,
                        decision,
                        verifier: c.principal.clone(),
                        baseline,
                        round,
                        verdict,
                    },
                );
                self.dirty = true;
                Ok(answer)
            }
            Publish {
                decision,
                version,
                digest,
            } => {
                grant.require("publish")?;
                let scope = self.scope(&decision)?.to_string();
                let review = self
                    .reviews
                    .values()
                    .find(|r| {
                        r.decision == decision
                            && r.scope == scope
                            && r.verdict.digest == digest
                            && r.verdict.passed
                    })
                    .ok_or("no independent pass")?;
                if self.groups[&decision].proposer == c.principal || review.verifier == c.principal
                {
                    return Err("independent publisher required".into());
                }
                let (baseline, verdict) =
                    self.compare(&decision, &version, &review.round, access, now)?;
                if baseline != review.baseline || !verdict.passed || verdict.digest != digest {
                    return Err("review no longer applies".into());
                }
                let draft = self
                    .library
                    .candidate(&scope, &decision, now)
                    .ok_or("candidate unavailable")?;
                for root in verdict.roots.iter().chain(&draft.roots) {
                    check_root(grant, root)?;
                }
                let roots: Vec<_> = verdict.roots.into_iter().collect();
                self.library
                    .publish(&scope, &decision, &version, &digest, &roots, now)?;
                self.dirty = true;
                Ok(json!({"version":version}))
            }
            Recall {
                scope,
                complete,
                can_check,
                gap_irrelevant,
            } => {
                grant.require("use")?;
                Ok(json!(self.library.recall(
                    &scope,
                    complete,
                    can_check,
                    gap_irrelevant,
                    now
                )))
            }
            Feedback {
                scope,
                decision,
                version,
                feedback,
            } => {
                grant.require("feedback")?;
                check_root(grant, &feedback.outcome_root)?;
                self.library
                    .feedback(&scope, &decision, &version, feedback, now)?;
                self.dirty = true;
                Ok(json!({"recorded":true}))
            }
            Rollback { scope, version } => {
                grant.require("publish")?;
                let restored = self.library.rollback(&scope, &version, now)?;
                self.dirty = true;
                Ok(json!({"version":restored}))
            }
            Withdraw { root } => {
                grant.require("withdraw")?;
                check_root(grant, &root)?;
                let retired = self.revoke(&root);
                Ok(json!({"blocked":true,"retired":retired}))
            }
        }
    }
}

// Only a separate, explicitly authorized publishing worker can enable an
// advisory skill automatically. Its transaction uses the normal publication
// path, including a fresh replay against the current roots and baseline.
fn tick(project: &Project, p: &Profile) -> Res<Value> {
    let mut report = capture::drain(project, p)?;
    if p.client.auto_publish && p.allowed("publish") {
        let count = p.transaction(project, |state, grant, access, now| {
            grant.require("publish")?;
            let jobs: Vec<_> = state
                .reviews
                .values()
                .filter(|r| r.verdict.passed)
                .map(|r| Request::Publish {
                    decision: r.decision.clone(),
                    version: r.verdict.candidate_digest.clone(),
                    digest: r.verdict.digest.clone(),
                })
                .collect();
            Ok(jobs
                .into_iter()
                .filter_map(|job| state.run(job, &p.client, grant, access, now).ok())
                .count())
        })?;
        report["published"] = json!(count);
    }
    Ok(report)
}

pub(crate) fn command(project: &Project, args: &crate::cli::Args) -> util::Result<i32> {
    let controls = ["on", "off", "tick", "status"]
        .iter()
        .filter(|a| args.flag(a))
        .count()
        + usize::from(!args.opt("keep_days").is_empty());
    if controls > 1 {
        crate::bail!("choose one distill operation");
    }
    if args.flag("on") || !args.opt("keep_days").is_empty() {
        commands::human("Resuming question capture or changing retention")?;
    }
    if let Some(output) = local::control(project, args).map_err(util::HarnessError::new)? {
        commands::say(&output.to_string());
        return Ok(0);
    }
    let answer = if args.flag("tick") {
        let profile = Profile::open(project).map_err(util::HarnessError::new)?;
        tick(project, &profile)
    } else {
        let mut bytes = Vec::new();
        std::io::stdin().take(1_048_577).read_to_end(&mut bytes)?;
        if bytes.len() > 1_048_576 {
            crate::bail!("request exceeds 1 MiB");
        }
        let request = serde_json::from_slice(&bytes)
            .map_err(|_| util::HarnessError::new("invalid distillation request"))?;
        if local::managed() {
            let profile = Profile::open(project).map_err(util::HarnessError::new)?;
            profile.transaction(project, |state, grant, access, now| {
                state.run(request, &profile.client, grant, access, now)
            })
        } else {
            if matches!(request, Request::Snapshot { .. } | Request::Withdraw { .. }) {
                commands::human("Reading or withdrawing local originals")?;
            }
            local::request(project, request)
        }
    }
    .map_err(util::HarnessError::new)?;
    commands::say(&answer.to_string());
    Ok(0)
}
