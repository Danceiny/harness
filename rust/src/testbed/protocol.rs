//! The provider protocol, version 1: one JSON request on stdin, one JSON response on stdout. The
//! normative text is `docs/testbed-protocol.md`; the JSON Schemas are `rust/data/testbed/*.schema.json`
//! (`harness testbed schema`). These types are the reference, and a test holds them to the schemas.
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

/// The JSON Schemas of version 1, as `harness testbed schema <name>` prints them.
pub const SCHEMAS: [(&str, &str); 3] = [
    (
        "request",
        include_str!("../../data/testbed/request.schema.json"),
    ),
    (
        "response",
        include_str!("../../data/testbed/response.schema.json"),
    ),
    (
        "manifest",
        include_str!("../../data/testbed/manifest.schema.json"),
    ),
];

/// Why a request failed, as `code` names it. `error` says it for people; `code` is for programs.
pub const CODES: [&str; 9] = [
    // The operation, the protocol version or a parameter's value is not offered.
    "unsupported",
    // The request does not say what it must (a missing or malformed field).
    "invalid",
    // The instance, resource or effect named does not exist.
    "not_found",
    // A conditional write found the resource moved; `conflict` names the version now.
    "conflict",
    // The resource is claimed by someone else.
    "held",
    // Only a person can give what is missing; `needs_human` says who and what.
    "needs_human",
    // The system behind the provider cannot be reached now; the same request may succeed later.
    "unavailable",
    // The provider's own policy refuses it (a production target, an action it does not allow).
    "refused",
    // The provider failed in a way it cannot name.
    "internal",
];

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
    pub const ALL: [Op; 9] = [
        Op::Discover,
        Op::Identify,
        Op::Health,
        Op::Claim,
        Op::Unclaim,
        Op::Prepare,
        Op::Act,
        Op::Observe,
        Op::Compensate,
    ];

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
    /// Unique per call. A provider that sees a write again under the same id answers as it did the
    /// first time and does not apply it twice: a caller may retry after a lost answer.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// Who is asking: the engineer's id. With `task`, what a claim or an effect is recorded under in
    /// the shared system, so two engineers' tasks never pass for one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub actor: String,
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
    /// With `ok: false`: one of [`CODES`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

impl Response {
    /// Where this response breaks the protocol for `op`, one line each; empty when it keeps it. A
    /// response that breaks it is not acted on: harness cannot tell what the provider meant.
    pub fn violations(&self, op: Op) -> Vec<String> {
        let mut out = Vec::new();
        let code = self.code.as_deref().unwrap_or_default();
        if !self.ok {
            if self
                .error
                .as_deref()
                .is_none_or(|text| text.trim().is_empty())
            {
                out.push("ok is false and error says nothing".to_string());
            }
            if code.is_empty() {
                out.push("ok is false and code is missing".to_string());
            }
        }
        if !code.is_empty() && !CODES.contains(&code) {
            out.push(format!("code `{code}` is not one of {}", CODES.join(", ")));
        }
        if self.ok && self.conflict.is_some() {
            out.push("ok is true and conflict is set".to_string());
        }
        if self.conflict.is_some() && !self.ok && code != "conflict" {
            out.push("conflict is set and code is not conflict".to_string());
        }
        if self.needs_human.is_some() && !self.ok && code != "needs_human" {
            out.push("needs_human is set and code is not needs_human".to_string());
        }
        if let Some(claim) = &self.claim {
            if claim.resource.is_empty() || claim.token.is_empty() {
                out.push("a claim names no resource or no token".to_string());
            }
        }
        for effect in &self.effects {
            if effect.id.is_empty() {
                out.push(format!("an effect has no id ({})", effect.what));
            }
            if effect.kind != "real" && effect.kind != "undo" {
                out.push(format!(
                    "effect {} is of kind `{}`, not real or undo",
                    effect.id, effect.kind
                ));
            }
        }
        for (key, fact) in &self.facts {
            if super::dimension_of(key) == "custom" {
                out.push(format!(
                    "fact {key} is in no dimension (one of {})",
                    super::DIMENSIONS.join(", ")
                ));
            }
            if !fact.at.is_empty() && crate::util::parse_iso(&fact.at).is_err() {
                out.push(format!("fact {key}: at `{}` is not a time", fact.at));
            }
        }
        if self.ok && op == Op::Observe && self.satisfied.is_none() {
            out.push("observe answered ok without satisfied".to_string());
        }
        if self.ok && op == Op::Claim && self.claim.is_none() {
            out.push("claim answered ok without a claim".to_string());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema(name: &str) -> Value {
        let text = SCHEMAS.iter().find(|(known, _)| *known == name).unwrap().1;
        serde_json::from_str(text).unwrap_or_else(|error| panic!("{name}.schema.json: {error}"))
    }

    fn properties(schema: &Value) -> Vec<String> {
        let mut names: Vec<String> = schema["properties"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        names.sort();
        names
    }

    fn fields<T: Serialize>(value: &T) -> Vec<String> {
        let mut names: Vec<String> = serde_json::to_value(value)
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        names.sort();
        names
    }

    fn listed(values: &Value) -> Vec<String> {
        values
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn the_schemas_name_every_field_the_types_carry_and_no_other() {
        let request = Request {
            v: VERSION,
            id: "1".into(),
            actor: "ada".into(),
            op: Some(Op::Identify),
            provider: "p".into(),
            instance: "i".into(),
            task: "T".into(),
            deadline_s: 1,
            keys: vec!["code.x".into()],
            if_version: BTreeMap::from([("k".to_string(), "1".to_string())]),
            token: "t".into(),
            params: serde_json::json!({}),
        };
        assert_eq!(properties(&schema("request")), fields(&request));
        let fact = Fact {
            value: "v".into(),
            provider: "p".into(),
            at: "a".into(),
            version: "1".into(),
            read: "r".into(),
        };
        let response = Response {
            ok: true,
            facts: BTreeMap::from([("code.x".to_string(), fact.clone())]),
            instances: vec!["i".into()],
            claim: Some(Claim::default()),
            effects: vec![Effect::default()],
            needs_human: Some(NeedsHuman::default()),
            conflict: Some(BTreeMap::new()),
            satisfied: Some(true),
            error: Some("e".into()),
            code: Some("internal".into()),
        };
        let response_schema = schema("response");
        assert_eq!(properties(&response_schema), fields(&response));
        assert_eq!(properties(&response_schema["$defs"]["fact"]), fields(&fact));
        assert_eq!(
            properties(&response_schema["properties"]["claim"]),
            fields(&Claim::default())
        );
        assert_eq!(
            properties(&response_schema["properties"]["effects"]["items"]),
            fields(&Effect::default())
        );
        assert_eq!(
            properties(&response_schema["properties"]["needs_human"]),
            fields(&NeedsHuman::default())
        );
        let manifest = super::super::provider::Manifest::default();
        assert_eq!(properties(&schema("manifest")), fields(&manifest));
    }

    #[test]
    fn the_schemas_list_the_operations_codes_dimensions_and_scenarios_the_code_knows() {
        let ops: Vec<String> = Op::ALL.iter().map(|op| op.name().to_string()).collect();
        assert_eq!(listed(&schema("request")["properties"]["op"]["enum"]), ops);
        assert_eq!(
            listed(&schema("manifest")["properties"]["ops"]["items"]["enum"]),
            ops
        );
        assert_eq!(
            listed(&schema("response")["properties"]["code"]["enum"]),
            CODES.to_vec()
        );
        assert_eq!(
            listed(&schema("manifest")["properties"]["dimensions"]["items"]["enum"]),
            super::super::DIMENSIONS.to_vec()
        );
        assert_eq!(
            listed(&schema("manifest")["properties"]["scenario"]["additionalProperties"]["enum"]),
            super::super::SCENARIOS.to_vec()
        );
        let pattern = schema("response")["properties"]["facts"]["propertyNames"]["pattern"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(
            pattern,
            format!("^({})\\.", super::super::DIMENSIONS.join("|"))
        );
    }

    fn response(text: &str) -> Response {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn a_refusal_names_a_known_code_and_says_why() {
        assert!(
            response(r#"{"ok":false,"code":"held","error":"device 1 is claimed by T-2"}"#)
                .violations(Op::Claim)
                .is_empty()
        );
        let bare = response(r#"{"ok":false}"#).violations(Op::Claim);
        assert_eq!(
            bare,
            [
                "ok is false and error says nothing",
                "ok is false and code is missing"
            ]
        );
        let made_up = response(r#"{"ok":false,"code":"oops","error":"x"}"#).violations(Op::Claim);
        assert!(
            made_up[0].starts_with("code `oops` is not one of"),
            "{made_up:?}"
        );
    }

    #[test]
    fn what_a_response_says_must_agree_with_itself() {
        let both = response(r#"{"ok":true,"conflict":{"k":"2"}}"#).violations(Op::Prepare);
        assert_eq!(both, ["ok is true and conflict is set"]);
        let wrong = response(r#"{"ok":false,"code":"refused","error":"x","conflict":{"k":"2"}}"#)
            .violations(Op::Prepare);
        assert_eq!(wrong, ["conflict is set and code is not conflict"]);
        let effect = response(r#"{"ok":true,"effects":[{"id":"e1","what":"x","kind":"maybe"}]}"#)
            .violations(Op::Act);
        assert_eq!(effect, ["effect e1 is of kind `maybe`, not real or undo"]);
        let fact = response(r#"{"ok":true,"facts":{"hw":{"value":"B","at":"yesterday"}}}"#)
            .violations(Op::Identify);
        assert_eq!(fact.len(), 2, "{fact:?}");
        assert_eq!(
            response(r#"{"ok":true}"#).violations(Op::Observe),
            ["observe answered ok without satisfied"]
        );
        assert_eq!(
            response(r#"{"ok":true}"#).violations(Op::Claim),
            ["claim answered ok without a claim"]
        );
    }

    #[test]
    fn a_field_this_version_does_not_know_is_ignored_on_both_sides() {
        let grown: Response = serde_json::from_str(r#"{"ok":true,"x_future":{"a":1}}"#).unwrap();
        assert!(grown.ok);
        let request: Request =
            serde_json::from_str(r#"{"v":1,"op":"identify","x_future":true}"#).unwrap();
        assert_eq!(request.op, Some(Op::Identify));
    }
}
