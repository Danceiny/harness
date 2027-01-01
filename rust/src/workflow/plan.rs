//! Only names, bindings and predicates cross the planner boundary.
//! Validate the entire graph before the first operation.
use crate::{
    bail,
    util::{HarnessError, Result},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub type Facts = BTreeMap<String, String>;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub context: String,
    pub playbooks: Vec<String>,
    #[serde(default)]
    pub steps: Vec<Step>,
    #[serde(default)]
    pub checks: Vec<Check>,
    #[serde(default)]
    pub explore: bool,
    #[serde(default)]
    pub blocked: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub id: String,
    pub capability: String,
    #[serde(default)]
    pub inputs: Facts,
    #[serde(default)]
    pub needs: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub fact: String,
    pub equals: String,
    pub reason: String,
    pub covers: Vec<String>,
}

pub struct Call<'a> {
    pub step: &'a Step,
    pub provider: &'a str,
    pub profile: &'a Value,
    pub capability: &'a str,
    pub upstream: Facts,
    pub outputs: BTreeSet<String>,
}

fn names(data: &Value) -> BTreeSet<String> {
    data.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect()
}

impl Plan {
    pub fn compile<'a>(
        &'a self,
        books: &BTreeMap<String, Value>,
        orgs: &'a Value,
    ) -> Result<Vec<Call<'a>>> {
        if let Some(reason) = &self.blocked {
            bail!("planner needs a prerequisite: {reason}")
        }
        if self.playbooks.is_empty() || self.playbooks.iter().any(|name| !books.contains_key(name))
        {
            bail!("select one or more installed playbooks")
        }
        if self.steps.is_empty()
            || self.steps.len() > 32
            || self.checks.len() > 64
            || self.explore != self.checks.is_empty()
        {
            bail!("expected 1–32 steps and 1–64 acceptance checks, or explore=true without checks")
        }
        let mut graph = BTreeMap::new();
        for step in &self.steps {
            let id = step.id.as_str();
            if id.is_empty()
                || id.len() > 64
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                || graph.contains_key(id)
            {
                bail!("invalid or repeated step id {id}")
            }
            let (org, cap) = step
                .capability
                .split_once(':')
                .ok_or_else(|| HarnessError::new("use infra:capability"))?;
            let plugin = &orgs[org];
            let spec = plugin["capabilities"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|v| v["id"] == cap)
                .ok_or_else(|| {
                    HarnessError::new(format!(
                        "{} unavailable: inspect the project infrastructure catalogue",
                        step.capability
                    ))
                })?;
            let profile = &plugin["profiles"][spec["profile"].as_str().unwrap_or("")];
            if self.explore
                && ["act", "prepare", "claim"]
                    .iter()
                    .any(|key| profile.get(key).is_some())
            {
                bail!("exploration needs a read-only profile")
            }
            let inputs: BTreeSet<_> = spec["inputs"]
                .as_object()
                .into_iter()
                .flat_map(|v| v.keys())
                .collect();
            if step.inputs.keys().collect::<BTreeSet<_>>() != inputs
                || step
                    .inputs
                    .values()
                    .any(|v| v.trim().is_empty() || v.len() > 4096)
            {
                bail!("{id}: expected these nonempty inputs: {inputs:?}")
            }
            graph.insert(id, (org, cap, plugin, profile, spec));
        }
        let mut calls = Vec::new();
        let mut seen = BTreeSet::new();
        while calls.len() < self.steps.len() {
            let Some(step) = self.steps.iter().find(|s| {
                !seen.contains(s.id.as_str()) && s.needs.iter().all(|id| seen.contains(id.as_str()))
            }) else {
                bail!("cycle or unknown dependency in workflow")
            };
            let (org, cap, plugin, profile, spec) = graph[step.id.as_str()];
            let mut upstream = Facts::new();
            for key in names(&spec["requires"]) {
                let producers: Vec<_> = step
                    .needs
                    .iter()
                    .filter(|id| {
                        let (source, _, _, _, other) = graph[id.as_str()];
                        org == source && names(&other["outputs"]).contains(&key)
                    })
                    .collect();
                let [source] = producers.as_slice() else {
                    bail!(
                        "{}: need one producer of {key} from {org} in needs",
                        step.id
                    )
                };
                upstream.insert(key.clone(), format!("{source}:{key}"));
            }
            if let Some(act) = profile.get("act") {
                if !step.inputs.is_empty() {
                    bail!("actions must bind observed facts, not planner inputs")
                }
                let bindings = act
                    .as_object()
                    .ok_or_else(|| HarnessError::new("expected an action table"))?;
                let mut keys = BTreeSet::new();
                for (name, value) in bindings {
                    if let Some(key) = value["from"].as_str() {
                        if value.as_object().unwrap().len() != 1 {
                            bail!("invalid binding for {name}")
                        }
                        keys.insert(key.to_owned());
                    } else if !value.is_string() {
                        bail!("expected a string or observation binding for {name}")
                    }
                }
                if keys != upstream.keys().cloned().collect()
                    || ["operation", "recovery"]
                        .iter()
                        .any(|field| !act[*field]["from"].is_string())
                {
                    bail!("act needs observed operation and recovery bindings and must use exactly the declared upstream facts")
                }
            }
            let outputs = names(&spec["outputs"]);
            if outputs.is_empty() {
                bail!("{} declares no observable result", step.capability)
            }
            calls.push(Call {
                step,
                provider: plugin["provider"].as_str().unwrap_or(""),
                profile,
                capability: cap,
                upstream,
                outputs,
            });
            seen.insert(step.id.as_str());
        }
        for check in &self.checks {
            if check.reason.trim().is_empty()
                || check.equals.is_empty()
                || !calls.iter().any(|call| {
                    call.outputs
                        .iter()
                        .any(|key| check.fact == format!("{}:{key}", call.step.id))
                })
            {
                bail!(
                    "check needs a declared step:fact, expected value and reason: {}",
                    check.fact
                )
            }
        }
        Ok(calls)
    }
}
