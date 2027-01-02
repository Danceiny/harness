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
use crate::util::{self, HarnessError, Result};

/// The ledger's file name in a task's directory.
pub const FILE: &str = "testbed.json";
/// The Definition-of-Done item a non-empty ledger fails; absent when the task has no ledger.
pub const ITEM: &str = "testbed";
pub const TEXT: &str = "Nothing this task claimed or changed in a shared environment is still held";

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
    /// The prepare request, never a compensation token. While awaiting a
    /// receipt its effect.id stays empty and only a read can resolve it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preparation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restore: Option<(String, String)>,
    pub provider: String,
    pub instance: String,
    pub effect: Effect,
    /// When it was recorded, RFC 3339 UTC.
    pub at: String,
    /// Empty while open; the evidence or note of its compensation once done.
    pub compensated: String,
}

impl Open {
    pub fn awaiting_receipt(&self) -> bool {
        self.preparation.is_some() && self.effect.id.is_empty() && self.compensated.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ledger {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recovery: Vec<super::recovery::Intent>,
    pub claims: Vec<Held>,
    pub effects: Vec<Open>,
}

impl Ledger {
    /// The ledger in `task_dir`; an absent file is an empty ledger. A file that does not read as a
    /// ledger is an error naming it, never an empty ledger: that would let a task close with a real
    /// effect still open.
    pub fn load(task_dir: &Path) -> Result<Ledger> {
        let path = task_dir.join(FILE);
        let Some(value) = util::read_json(&path)? else {
            return Ok(Ledger::default());
        };
        serde_json::from_value(value).map_err(|error| {
            HarnessError::new(format!(
                "{} is not a testbed ledger ({})",
                path.display(),
                error
            ))
        })
    }

    /// Write the ledger through a temporary file and a rename.
    pub fn save(&self, task_dir: &Path) -> Result<()> {
        let _guard = util::locked(&task_dir.join("testbed-write"), util::LOCK_TIMEOUT)?;
        let mut next = self.clone();
        let previous = Self::load(task_dir)?;
        // A stale writer can neither lose a pending preparation nor replace its
        // receipt with a pre-call snapshot. Tokens can be reused across runs.
        for old in previous.effects.iter().filter(|e| e.preparation.is_some()) {
            match next
                .effects
                .iter_mut()
                .find(|e| e.preparation == old.preparation)
            {
                None => next.effects.push(old.clone()),
                Some(e)
                    if !old.compensated.is_empty()
                        || (!old.effect.id.is_empty() && e.effect.id.is_empty()) =>
                {
                    *e = old.clone()
                }
                _ => {}
            }
        }
        // A stale claim or stage writer must never erase an in-flight action or reopen it.
        for intent in previous.recovery {
            let matches = |e: &Open| e.provider == intent.provider && e.effect.id == intent.id;
            let old = previous
                .effects
                .iter()
                .find(|e| matches(e))
                .ok_or_else(|| HarnessError::new("missing recovery effect"))?;
            if !next.recovery.contains(&intent) {
                next.recovery.push(intent.clone());
                next.effects.retain(|e| !matches(e));
                next.effects.push(old.clone());
            } else if !old.compensated.is_empty() {
                if let Some(entry) = next.effects.iter_mut().find(|e| matches(e)) {
                    *entry = old.clone();
                }
            }
        }
        let value =
            serde_json::to_value(next).map_err(|error| HarnessError::new(error.to_string()))?;
        util::write_json(&task_dir.join(FILE), &value, util::DEFAULT_MODE)
    }

    /// The spec keys held under a claim: what [`super::spec::Spec::check`] takes as `claimed`.
    pub fn claimed_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self
            .claims
            .iter()
            .flat_map(|held| held.keys.iter().cloned())
            .collect();
        keys.sort();
        keys.dedup();
        keys
    }

    /// Effects with an actual provider token, eligible for compensation.
    pub fn open_effects(&self) -> Vec<&Open> {
        self.effects
            .iter()
            .filter(|open| open.compensated.is_empty() && !open.awaiting_receipt())
            .collect()
    }

    /// Why the task may not close: one line per open effect and per claim still held. Empty when
    /// nothing holds it.
    pub fn holds_task(&self) -> Vec<String> {
        let effects = self
            .effects
            .iter()
            .filter(|e| e.compensated.is_empty())
            .map(|open| {
                format!(
                    "{}: {} ({}) is not undone",
                    open.provider, open.effect.what, open.effect.kind
                )
            });
        let claims = self.claims.iter().map(|held| {
            format!(
                "{}: {} is still claimed (expires {})",
                held.provider, held.claim.resource, held.claim.expires
            )
        });
        effects.chain(claims).collect()
    }

    /// Record `effect`; an effect with the same provider and id is not added twice.
    pub fn add_effect(&mut self, provider: &str, instance: &str, effect: Effect, at: &str) {
        if self
            .effects
            .iter()
            .any(|open| open.provider == provider && open.effect.id == effect.id)
        {
            return;
        }
        self.effects.push(Open {
            preparation: None,
            restore: None,
            provider: provider.to_string(),
            instance: instance.to_string(),
            effect,
            at: at.to_string(),
            compensated: String::new(),
        });
    }

    /// Mark the effect `id` of `provider` compensated with `note`. False when there is none open.
    pub fn compensate(&mut self, provider: &str, id: &str, note: &str) -> bool {
        match self.effects.iter_mut().find(|open| {
            open.provider == provider && open.effect.id == id && open.compensated.is_empty()
        }) {
            Some(open) => {
                open.compensated = note.to_string();
                true
            }
            None => false,
        }
    }

    /// Remember a claim; a claim on the same provider and resource replaces the older one.
    pub fn add_claim(&mut self, held: Held) {
        self.claims.retain(|old| {
            !(old.provider == held.provider && old.claim.resource == held.claim.resource)
        });
        self.claims.push(held);
    }

    /// Forget the claim on `resource` of `provider`. False when there is none.
    pub fn release(&mut self, provider: &str, resource: &str) -> bool {
        let before = self.claims.len();
        self.claims
            .retain(|held| !(held.provider == provider && held.claim.resource == resource));
        self.claims.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    fn effect(id: &str, what: &str, kind: &str) -> Effect {
        Effect {
            id: id.to_string(),
            what: what.to_string(),
            kind: kind.to_string(),
        }
    }

    fn held(provider: &str, resource: &str, token: &str, keys: &[&str]) -> Held {
        Held {
            provider: provider.to_string(),
            instance: "i1".to_string(),
            claim: Claim {
                resource: resource.to_string(),
                token: token.to_string(),
                expires: "2026-12-25T12:00:00Z".to_string(),
            },
            keys: keys.iter().map(|k| k.to_string()).collect(),
        }
    }

    #[test]
    fn stale_writers_cannot_erase_or_reopen_a_discovered_preparation() {
        let dir = TempDir::new("harness-prepare-").unwrap();
        let mut ledger = Ledger::default();
        ledger.effects.push(Open {
            provider: "pool".into(),
            instance: "b".into(),
            preparation: Some("request".into()),
            restore: Some(("config.mode".into(), util::digest("disabled", 64))),
            ..Default::default()
        });
        ledger.save(dir.path()).unwrap();
        let pending = ledger.clone();
        Ledger::default().save(dir.path()).unwrap();
        assert_eq!(Ledger::load(dir.path()).unwrap(), pending);
        assert!(ledger.open_effects().is_empty());
        assert_eq!(ledger.holds_task().len(), 1);
        ledger.effects[0].effect = effect("receipt", "enable mode", "undo");
        ledger.save(dir.path()).unwrap();
        pending.save(dir.path()).unwrap();
        assert_eq!(Ledger::load(dir.path()).unwrap(), ledger);
        let stale = ledger.clone();
        assert!(ledger.compensate("pool", "receipt", "verified"));
        ledger.save(dir.path()).unwrap();
        stale.save(dir.path()).unwrap();
        assert_eq!(Ledger::load(dir.path()).unwrap(), ledger);
    }

    #[test]
    fn an_absent_ledger_is_empty() {
        let dir = TempDir::new("harness-ledger-").unwrap();
        assert_eq!(Ledger::load(dir.path()).unwrap(), Ledger::default());
        assert!(Ledger::default().holds_task().is_empty());
    }

    #[test]
    fn a_saved_ledger_loads_back_and_leaves_no_temporary_file() {
        let dir = TempDir::new("harness-ledger-").unwrap();
        let mut ledger = Ledger::default();
        ledger.add_claim(held("account", "acct-7", "41", &["identity.account"]));
        ledger.add_effect(
            "orders",
            "i1",
            effect("o-42", "order 42 placed", "real"),
            "2026-12-25T10:00:00Z",
        );
        ledger.save(dir.path()).unwrap();
        assert_eq!(Ledger::load(dir.path()).unwrap(), ledger);
        let mut names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, vec!["testbed-write.lock", FILE]);
        let text = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
        assert!(text.contains("\n  \"claims\""), "pretty JSON: {text}");
    }

    #[test]
    fn a_corrupt_ledger_is_an_error_naming_the_file() {
        let dir = TempDir::new("harness-ledger-").unwrap();
        let path = dir.path().join(FILE);
        for text in ["{not json", "{\"claims\": 3}"] {
            std::fs::write(&path, text).unwrap();
            let error = Ledger::load(dir.path()).unwrap_err().to_string();
            assert!(error.contains(&path.display().to_string()), "{error}");
        }
    }

    #[test]
    fn claimed_keys_are_the_sorted_union_of_held_claims() {
        let mut ledger = Ledger::default();
        ledger.add_claim(held("a", "r1", "1", &["route.lane", "identity.account"]));
        ledger.add_claim(held("b", "r2", "1", &["identity.account", "data.order"]));
        assert_eq!(
            ledger.claimed_keys(),
            vec!["data.order", "identity.account", "route.lane"]
        );
    }

    #[test]
    fn an_effect_is_recorded_once_and_closes_when_compensated() {
        let mut ledger = Ledger::default();
        ledger.add_effect(
            "orders",
            "i1",
            effect("o-42", "order 42 placed", "real"),
            "t1",
        );
        ledger.add_effect(
            "orders",
            "i1",
            effect("o-42", "order 42 placed again", "real"),
            "t2",
        );
        ledger.add_effect(
            "flags",
            "i1",
            effect("o-42", "flag x set to on", "undo"),
            "t3",
        );
        assert_eq!(ledger.effects.len(), 2);
        assert_eq!(ledger.effects[0].at, "t1");
        assert_eq!(ledger.open_effects().len(), 2);
        assert!(!ledger.compensate("orders", "nope", "x"));
        assert!(ledger.compensate("orders", "o-42", "refund r-9"));
        assert!(
            !ledger.compensate("orders", "o-42", "twice"),
            "already compensated"
        );
        assert_eq!(ledger.effects[0].compensated, "refund r-9");
        let open: Vec<&str> = ledger
            .open_effects()
            .iter()
            .map(|o| o.provider.as_str())
            .collect();
        assert_eq!(open, vec!["flags"]);
    }

    #[test]
    fn a_claim_on_the_same_resource_replaces_the_older_and_release_forgets_it() {
        let mut ledger = Ledger::default();
        ledger.add_claim(held("account", "acct-7", "41", &["identity.account"]));
        ledger.add_claim(held("account", "acct-7", "42", &["identity.account"]));
        ledger.add_claim(held("other", "acct-7", "1", &[]));
        assert_eq!(ledger.claims.len(), 2);
        assert_eq!(
            ledger
                .claims
                .iter()
                .find(|h| h.provider == "account")
                .unwrap()
                .claim
                .token,
            "42"
        );
        assert!(!ledger.release("account", "acct-8"));
        assert!(ledger.release("account", "acct-7"));
        assert!(!ledger.release("account", "acct-7"));
        assert_eq!(ledger.claims.len(), 1);
    }

    #[test]
    fn open_effects_and_held_claims_hold_the_task() {
        let mut ledger = Ledger::default();
        ledger.add_effect(
            "orders",
            "i1",
            effect("o-42", "order 42 placed", "real"),
            "t1",
        );
        ledger.add_effect(
            "flags",
            "i1",
            effect("f-1", "flag x set to on", "undo"),
            "t1",
        );
        ledger.compensate("flags", "f-1", "reset");
        ledger.add_claim(held("account", "acct-7", "41", &[]));
        assert_eq!(
            ledger.holds_task(),
            vec![
                "orders: order 42 placed (real) is not undone".to_string(),
                "account: acct-7 is still claimed (expires 2026-12-25T12:00:00Z)".to_string(),
            ]
        );
        ledger.compensate("orders", "o-42", "cancelled");
        ledger.release("account", "acct-7");
        assert!(ledger.holds_task().is_empty());
    }
}
