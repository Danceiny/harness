//! Verifiable environments (H8, #316): what a claim must run on, who provides it, and the proof that a
//! run reached it.
//!
//! The kernel stays thin. It states what a check needs ([`spec`]), asks a provider (an executable
//! speaking [`protocol`] v1, or the built-in local command) to identify the instance ([`provider`]),
//! refuses to run where the fingerprint does not satisfy the spec, validates optimistically that
//! nothing it read changed during the run ([`validate`]), and keeps claims and real effects on a
//! per-task ledger that holds the task open until they are undone ([`ledger`]). Shared resources are
//! never locked on this machine: other developers' machines would not see the lock. Isolation comes
//! first; what is shared carries the resource's own version, and writes are conditional on it.
pub mod broker;
pub mod ledger;
mod pipes;
mod pool;
pub mod protocol;
pub mod provider;
pub mod recovery;
pub mod resolve;
mod reuse;
pub mod run;
mod scheduler;
pub mod selection;
mod shared;
pub mod spec;
pub mod stage;
pub mod validate;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The eleven dimensions an environment is described in. A fact's key starts with one of them and a
/// dot (`code.search`, `route.lane`); a key without a known dimension belongs to `custom` — how the
/// keys of `on` from before H8 (`hw`, `env`) keep working.
pub const DIMENSIONS: [&str; 11] = [
    "code", "route", "config", "data", "identity", "client", "ext", "net", "time", "traffic",
    "observe",
];

/// The authorization scenarios an operation that changes something may declare: those of
/// [`crate::auth`], so a provider's operation is asked about like any other.
pub const SCENARIOS: [&str; 8] = [
    "money",
    "external-message",
    "data-loss",
    "exposure",
    "publish",
    "access",
    "shared-change",
    "owner-decision",
];

/// The dimension of a fact key: `code.search` → `code`; `hw` → `custom`.
pub fn dimension_of(key: &str) -> &str {
    match key.split_once('.') {
        Some((head, _)) if DIMENSIONS.contains(&head) => DIMENSIONS
            .iter()
            .find(|d| **d == head)
            .copied()
            .unwrap_or("custom"),
        _ => "custom",
    }
}

/// One value of the environment, as a provider read it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fact {
    pub value: String,
    /// The provider that read it: `local` for the built-in local command, `declared` for a value
    /// nobody read.
    pub provider: String,
    /// When it was read, UTC, RFC 3339.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub at: String,
    /// The resource's own version of what was read (a k8s `resourceVersion`, an etcd revision, a
    /// config centre's version, a Git object id). Empty when the system offers none: such a fact
    /// cannot be validated optimistically, and the record says so.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// For the local provider, the command that printed it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub read: String,
}

impl Fact {
    pub fn is_read(&self) -> bool {
        self.provider != "declared" && !self.provider.is_empty()
    }
}

/// Every fact read for one instance, by key.
pub type Fingerprint = BTreeMap<String, Fact>;

/// What the task under way gives a spec to bind to: the commit of each repository it changed,
/// `repository name → full commit`. A repository the task did not change is not bound: whatever
/// version runs it shows the task as well as any. One with uncommitted changes is in `dirty`: no
/// deployment can run what is not committed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskBinding {
    pub heads: BTreeMap<String, String>,
    pub dirty: std::collections::BTreeSet<String>,
}

/// What a run on a verifiable environment adds to its evidence, sealed with the rest of the record.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// The spec the run was checked against, as [`spec::Spec::describe`] gives it.
    pub spec: String,
    /// The provider that identified the instance, if any beyond the local commands.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub provider: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub instance: String,
    /// The matrix cell this run is, `key → value`, when the spec expanded into more than one.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub cell: BTreeMap<String, String>,
    /// Every fact read before the run.
    pub fingerprint: Fingerprint,
    /// The same facts read again after the run, compared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validation: Option<validate::Validation>,
    /// The observation windows, each with its samples.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<validate::Window>,
}

/// The facts as the record of a run before H8 kept them, so `--on` items and claims keep reading
/// them: a fact read by anyone is `read`, a declared one `declared`.
pub fn under_test_of(fingerprint: &Fingerprint) -> BTreeMap<String, crate::evidence::UnderTest> {
    fingerprint
        .iter()
        .map(|(key, fact)| {
            let read = if fact.read.is_empty() {
                format!("provider {}", fact.provider)
            } else {
                fact.read.clone()
            };
            let value = if fact.is_read() {
                crate::evidence::UnderTest {
                    value: fact.value.clone(),
                    source: "read".to_string(),
                    read,
                }
            } else {
                crate::evidence::UnderTest::declared(&fact.value)
            };
            (key.clone(), value)
        })
        .collect()
}
