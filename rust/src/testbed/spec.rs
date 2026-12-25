//! What a claim needs of its environment: constraints per fact key, read from a project item's
//! `[dod.item.env]` table, or from `on` (equality) for items written before H8.
//!
//! ```toml
//! [dod.item.env]
//! "code.*"        = { bound = "task" }
//! "route.lane"    = { isolate = "task" }
//! "data.rate_with_addon" = { at_least = 1, fresh_days = 1 }
//! "identity.supplier" = { claim = true, premise = "addon_enabled" }
//! "ext.supplier"  = { equals = "sandbox" }
//! "client.app"    = { one_of = ["oldest-supported", "latest"] }
//! "client.fw"     = { at_least_version = "2.1" }
//! "observe.order" = { within_s = 300, until = "addon present" }
//! "hw"            = "B"                     # a bare string is equality
//! ```
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Fingerprint, TaskBinding};
use crate::util::Result;

/// One constraint on one key (or, for `bound`, on every key matching a `prefix.*` pattern).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Constraint {
    /// The value is exactly this.
    Equals { value: String },
    /// The value is one of these. In a spec, this also expands into a matrix: one cell per value.
    OneOf { values: Vec<String> },
    /// The value, read as a dotted version (`2.10` > `2.9`), is at least this.
    AtLeastVersion { version: String },
    /// Every key matching the pattern holds the task's commit for the repository named by the key's
    /// last segment (`code.search` → repository `search`).
    BoundToTask,
    /// The value, read as a number, is at least `count`; with `fresh_s`, the fact was read no longer
    /// ago than that. `premise`, when given, names what is counted, for messages.
    AtLeast { count: f64, fresh_s: Option<u64> },
    /// The resource is the task's own: a provider prepares it per task (a lane, a colour tag, a data
    /// prefix). Satisfied by a fact whose value names the task id.
    Isolated,
    /// A single-use resource claimed in its own system of record. Satisfied by a fact read under a
    /// claim on this task's ledger (see [`super::ledger`]). `premise`, when given, must also hold:
    /// the provider reports it as the fact `<key>.<premise>` = `true`.
    Claimed { premise: Option<String> },
    /// Not a check on a fact read before the run: the result is read by `observe` within
    /// `within_s` seconds until `until` holds (see [`super::validate::observe`]).
    Window { within_s: u64, until: String },
}

/// A key's constraint as the spec wrote it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    /// A fact key, or `prefix.*` for [`Constraint::BoundToTask`].
    pub key: String,
    pub constraint: Constraint,
}

/// What one claim needs. Keys in the order written.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Spec {
    pub rules: Vec<Rule>,
}

/// One way a fingerprint fails a spec: which key, what was wanted, what was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mismatch {
    pub key: String,
    pub wanted: String,
    /// What was found, or `nothing read` when the key is absent.
    pub found: String,
}

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} wanted, found {}", self.key, self.wanted, self.found)
    }
}

impl Spec {
    /// The spec of a `[dod.item.env]` table. A bare string is equality; a table takes exactly one of
    /// `equals`, `one_of`, `at_least_version`, `bound = "task"`, `at_least` (with optional
    /// `fresh_days` or `fresh_s`), `isolate = "task"`, `claim = true` (with optional `premise`),
    /// `within_s` with `until`. Anything else is refused with the key named.
    pub fn parse(table: &serde_json::Map<String, Value>) -> Result<Spec> {
        let _ = table;
        crate::bail!("testbed::spec::parse is not written yet")
    }

    /// The spec of `on = { hw = "B" }`: equality on each key, in key order. Never fails.
    pub fn from_on(on: &BTreeMap<String, String>) -> Spec {
        Spec {
            rules: on
                .iter()
                .map(|(key, value)| Rule { key: key.clone(), constraint: Constraint::Equals { value: value.clone() } })
                .collect(),
        }
    }

    /// The fact keys a provider must read for this spec: every key of every rule except windows;
    /// a `prefix.*` pattern stays as written (the provider expands it). `Claimed` with a premise adds
    /// `<key>.<premise>`.
    pub fn keys_to_read(&self) -> Vec<String> {
        Vec::new()
    }

    /// The cells of the matrix: one spec per combination of `OneOf` values, each `OneOf` replaced by
    /// `Equals`. A spec with no `OneOf` is one cell, itself. Cells in a stable order.
    pub fn expand(&self) -> Vec<Spec> {
        vec![self.clone()]
    }

    /// What `fingerprint` fails of this spec, given the task. Windows are skipped (they are checked by
    /// observing, after the run). `now` is RFC 3339 UTC, for `fresh_s`. `claimed` is the set of keys
    /// held under a claim on this task's ledger. Empty when every rule holds.
    pub fn check(
        &self,
        fingerprint: &Fingerprint,
        task: &TaskBinding,
        task_id: &str,
        claimed: &[String],
        now: &str,
    ) -> Vec<Mismatch> {
        let _ = (fingerprint, task, task_id, claimed, now);
        Vec::new()
    }

    /// One line for messages and the cache key: `ext.supplier=sandbox, code.* bound to the task, …`,
    /// stable for equal specs.
    pub fn describe(&self) -> String {
        String::new()
    }

    /// The windows of this spec, `(key, within_s, until)`.
    pub fn windows(&self) -> Vec<(String, u64, String)> {
        Vec::new()
    }
}
