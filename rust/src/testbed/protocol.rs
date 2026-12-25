//! The provider protocol, version 1: one JSON request on stdin, one JSON response on stdout.
//!
//! ```json
//! {"v": 1, "op": "identify", "provider": "lane", "instance": "lane-t42", "task": "T-…",
//!  "deadline_s": 60, "keys": ["code.search", "route.lane"], "params": {}}
//! ```
//! ```json
//! {"ok": true, "facts": {"route.lane": {"value": "t42", "at": "…", "version": "rv-88213"}},
//!  "claim": null, "effects": [], "needs_human": null, "conflict": null, "error": null}
//! ```
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Fact;

pub const VERSION: u32 = 1;

/// The nine operations. Their names on the wire are lower case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Discover,
    Identify,
    Health,
    Claim,
    Unclaim,
    Prepare,
    Act,
    Observe,
    Compensate,
}

impl Op {
    pub const ALL: [Op; 9] =
        [Op::Discover, Op::Identify, Op::Health, Op::Claim, Op::Unclaim, Op::Prepare, Op::Act, Op::Observe, Op::Compensate];

    pub fn name(self) -> &'static str {
        match self {
            Op::Discover => "discover",
            Op::Identify => "identify",
            Op::Health => "health",
            Op::Claim => "claim",
            Op::Unclaim => "unclaim",
            Op::Prepare => "prepare",
            Op::Act => "act",
            Op::Observe => "observe",
            Op::Compensate => "compensate",
        }
    }

    /// Read-only operations never change anything and are never authorized.
    pub fn read_only(self) -> bool {
        matches!(self, Op::Discover | Op::Identify | Op::Health | Op::Observe)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Request {
    pub v: u32,
    pub op: Option<Op>,
    pub provider: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub instance: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub task: String,
    pub deadline_s: u64,
    /// The fact keys asked for (identify, observe).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<String>,
    /// For a conditional write (prepare, unclaim, compensate): the version each key is expected to
    /// be at. A provider refuses with `conflict` when the resource has moved.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub if_version: BTreeMap<String, String>,
    /// For claim, unclaim and compensate: the claim or effect it is about.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub token: String,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub params: Value,
}

/// A claim on a single-use resource, held in the resource's own system of record.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Claim {
    /// The resource claimed, as the provider names it.
    pub resource: String,
    /// The fencing token: monotonic per resource. A write with an older token is refused by the
    /// resource, so a holder whose claim expired cannot do harm.
    pub token: String,
    /// When the claim frees itself in the shared system, RFC 3339 UTC.
    pub expires: String,
}

/// Something `act` or `prepare` changed that must be undone before the task closes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Effect {
    /// The provider's id for it, passed back as `token` to `compensate`.
    pub id: String,
    /// What it is, for people: `order 42 placed`, `flag x set to on`.
    pub what: String,
    /// `real` for an irreversible action on a real system, `undo` for a prepared change.
    pub kind: String,
}

/// What only a person can give: a supplier setting, an account, a grant.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NeedsHuman {
    /// Who can give it, as the provider knows them.
    pub owner: String,
    pub what: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Response {
    pub ok: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub facts: BTreeMap<String, Fact>,
    /// discover: the instances available.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub instances: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claim: Option<Claim>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs_human: Option<NeedsHuman>,
    /// A conditional write found the resource moved: the key and the version it is at now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflict: Option<BTreeMap<String, String>>,
    /// observe: true when the condition held before the deadline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub satisfied: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
