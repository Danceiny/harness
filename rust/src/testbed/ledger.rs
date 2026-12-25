//! The task's ledger of claims and effects: `<task dir>/testbed.json`.
//!
//! A claim is held in the resource's own system; the ledger only remembers its token so the task can
//! give it back. An effect is something a provider changed (`real` or `undo`) that must be
//! compensated before the task closes. Writes go through a temporary file and a rename, so a reader
//! never sees half a ledger; two sessions of one task appending at once is resolved by re-reading
//! under the existing task lock (the caller holds it).
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::protocol::{Claim, Effect};
use crate::util::Result;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Held {
    pub provider: String,
    pub instance: String,
    pub claim: Claim,
    /// The spec keys this claim satisfies.
    pub keys: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Open {
    pub provider: String,
    pub instance: String,
    pub effect: Effect,
    /// When it was recorded, RFC 3339 UTC.
    pub at: String,
    /// Empty while open; the evidence or note of its compensation once done.
    pub compensated: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ledger {
    pub claims: Vec<Held>,
    pub effects: Vec<Open>,
}

impl Ledger {
    /// The ledger in `task_dir`; an absent file is an empty ledger.
    pub fn load(task_dir: &Path) -> Result<Ledger> {
        let _ = task_dir;
        Ok(Ledger::default())
    }

    pub fn save(&self, task_dir: &Path) -> Result<()> {
        let _ = task_dir;
        crate::bail!("testbed::ledger::Ledger::save is not written yet")
    }

    /// The spec keys held under a claim: what [`super::spec::Spec::check`] takes as `claimed`.
    pub fn claimed_keys(&self) -> Vec<String> {
        Vec::new()
    }

    /// Effects not yet compensated.
    pub fn open_effects(&self) -> Vec<&Open> {
        Vec::new()
    }

    /// Why the task may not close: one line per open effect and per claim still held. Empty when
    /// nothing holds it.
    pub fn holds_task(&self) -> Vec<String> {
        Vec::new()
    }

    /// Record `effect`; an effect with the same provider and id is not added twice.
    pub fn add_effect(&mut self, provider: &str, instance: &str, effect: Effect, at: &str) {
        let _ = (provider, instance, effect, at);
    }

    /// Mark the effect `id` of `provider` compensated with `note`. False when there is none open.
    pub fn compensate(&mut self, provider: &str, id: &str, note: &str) -> bool {
        let _ = (provider, id, note);
        false
    }

    /// Remember a claim; a claim on the same provider and resource replaces the older one.
    pub fn add_claim(&mut self, held: Held) {
        let _ = held;
    }

    /// Forget the claim on `resource` of `provider`. False when there is none.
    pub fn release(&mut self, provider: &str, resource: &str) -> bool {
        let _ = (provider, resource);
        false
    }
}
