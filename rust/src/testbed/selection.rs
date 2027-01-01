//! Discover only on explicit project items. A plan is read-only until a unique target
//! is known. Every later call is pinned to that instance, including the final read.
use super::{
    protocol::{Op, Request},
    provider, resolve,
    run::{self, Sources},
    spec::{Constraint, Spec},
    stage::Plan,
    TaskBinding,
};
use crate::{
    bail,
    util::{self, Result},
};
use serde_json::json;
use std::collections::BTreeMap;

pub struct Choice {
    pub before: super::Fingerprint,
    pub instance: String,
    pub prepare: Vec<(String, String)>,
}

/// A project's optional intent hints let a task with an empty diff start discovery.
/// They can add checks, never suppress ones selected by changed paths.
pub fn hinted(item: &serde_json::Value, task: &crate::tasks::Task) -> bool {
    let intent = format!("{} {}", task.title, task.goal).to_lowercase();
    item.get("intent")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .any(|word| !word.trim().is_empty() && intent.contains(&word.to_lowercase()))
}

pub fn select(
    s: &Sources<'_>,
    spec: &Spec,
    plan: &Plan,
    item: &str,
    binding: &TaskBinding,
) -> Result<Choice> {
    let Some(m) = s.provider else {
        bail!("discover requires a provider")
    };
    let keys = spec.keys_to_read();
    let remote: Vec<_> = keys
        .iter()
        .filter(|k| !s.reads.contains_key(*k))
        .cloned()
        .collect();
    if remote.is_empty() {
        bail!("discover requires provider facts")
    }
    for (k, _) in &plan.prepare {
        if !remote.contains(k) {
            bail!("prepare {k} has no provider constraint to verify")
        }
    }
    if spec.expand().len() != 1 {
        bail!("discovery needs one target per check; split matrix cells into separate checks")
    }
    let answer = provider::call(
        m,
        Op::Discover,
        Request {
            task: s.task.into(),
            keys: remote,
            params: json!({"item":item}),
            ..Default::default()
        },
    )?;
    if let Some(need) = answer.needs_human {
        resolve::draft_ask(s.task, &need, item);
        bail!("{}: {} (owner {})", m.name, need.what, need.owner)
    }
    if !answer.ok || answer.instances.is_empty() {
        bail!(
            "{}: no matching instance for {} ({}) — {}",
            m.name,
            item,
            m.owner,
            answer.error.unwrap_or_default()
        )
    }
    let mut options = Vec::new();
    let mut gaps = Vec::new();
    let mut asks = Vec::new();
    let mut instances = answer.instances;
    instances.sort();
    instances.dedup();
    if instances.len() > 64 {
        bail!("too many candidates; narrow the provider query")
    }
    let needed = Spec {
        rules: spec
            .rules
            .iter()
            .filter(|r| {
                !matches!(
                    r.constraint,
                    Constraint::Claimed { .. } | Constraint::Window { .. }
                )
            })
            .cloned()
            .collect(),
    };
    for instance in instances {
        if instance.trim().is_empty() || instance.contains(char::is_control) {
            bail!("invalid instance identifier")
        }
        let read = match run::identify_at(s, &keys, &BTreeMap::new(), &instance) {
            Ok(r) => r,
            Err(e) => {
                gaps.push(format!("{instance}: {e}"));
                continue;
            }
        };
        if let Some(need) = read.needs_human {
            gaps.push(format!("{instance}: {} (owner {})", need.what, need.owner));
            asks.push(need);
            continue;
        }
        let wrong = needed.check(
            &read.fingerprint,
            binding,
            s.task,
            &[],
            &util::iso(util::now()),
        );
        let mut repairs = Vec::new();
        let mut blocked = false;
        for miss in wrong {
            if let Some(pair) = plan.prepare.iter().find(|(k, _)| *k == miss.key) {
                repairs.push(pair.clone());
            } else {
                blocked = true;
                gaps.push(format!("{instance}: {miss}"))
            }
        }
        if !blocked {
            let prepare = plan
                .prepare
                .iter()
                .filter(|p| repairs.contains(p))
                .cloned()
                .collect();
            let mut proposed = read.fingerprint.clone();
            for (k, v) in &repairs {
                if let Some(f) = proposed
                    .get_mut(k)
                    .filter(|f| f.is_read() && !f.version.is_empty())
                {
                    f.value.clone_from(v);
                } else {
                    blocked = true;
                    gaps.push(format!(
                        "{instance}: need a versioned observation before preparing {k}"
                    ));
                }
            }
            if !blocked
                && needed
                    .check(&proposed, binding, s.task, &[], &util::iso(util::now()))
                    .is_empty()
            {
                options.push(Choice {
                    instance,
                    prepare,
                    before: read.fingerprint,
                });
            } else if !blocked {
                gaps.push(format!(
                    "{instance}: proposed preparation does not satisfy the contract"
                ));
            }
        }
    }
    if options.is_empty() {
        for need in asks {
            resolve::draft_ask(s.task, &need, item)
        }
        bail!("{}: no matching environment for {item} (owner {}): {}; rerun testbed resolve after correction",m.name,m.owner,gaps.join("; "))
    }
    options.sort_by_key(|c| c.prepare.len());
    if options.len() > 1 && options[0].prepare.len() == options[1].prepare.len() {
        bail!(
            "ambiguous instances for {item}: {}; narrow the environment constraints",
            options
                .iter()
                .filter(|c| c.prepare.len() == options[0].prepare.len())
                .map(|c| c.instance.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
    Ok(options.remove(0))
}
