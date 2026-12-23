//! The shape of authorization rules, as a person writes them: built in (`data/policy.default.toml`),
//! overlaid in `$HARNESS_HOME/policy.toml`, and added to by a project's `[[auth.rule]]`.
//!
//! Only the shape lives here. What a rule means when a command is read is [`crate::auth`] and
//! [`crate::tripwires`]. A key this struct does not name is kept in `rest`, so a file written by a
//! newer harness still loads, and nothing a person wrote is silently dropped.
use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// A value that may be written once or as a list: `target = '(a@b)'` or `target = ['(a)', '(b)']`.
pub mod one_or_many {
    use super::*;

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<String>, D::Error> {
        use serde::de::Error;
        match Value::deserialize(deserializer)? {
            Value::String(text) => Ok(vec![text]),
            Value::Array(items) => items
                .into_iter()
                .map(|item| {
                    item.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| D::Error::custom("expected a string"))
                })
                .collect(),
            other => Err(D::Error::custom(format!(
                "expected a string or a list of strings, got {}",
                other
            ))),
        }
    }
}

/// One tripwire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    pub id: String,
    pub scenario: String,
    /// The label a request is filed under.
    pub scope: String,
    pub reason: String,
    /// A regular expression; `^` is the start of the simple command, `{options}` stands for the options between a program and its subcommand.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// A built-in detector, for what a regular expression cannot tell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detect: Option<String>,
    /// Exempts a match (tried on the same simple command).
    #[serde(rename = "unless", skip_serializing_if = "Option::is_none")]
    pub unless: Option<String>,
    /// A regular expression over a tool's name (connector tools).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// Globs over the file a tool writes.
    #[serde(
        deserialize_with = "one_or_many::deserialize",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub path: Vec<String>,
    /// How wide a standing grant made by counting is: exactly this command (the default), the same recipient (`target`), or this rule (`rule`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standing: Option<String>,
    /// Where the recipient is written: regular expressions with one group.
    #[serde(
        deserialize_with = "one_or_many::deserialize",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub target: Vec<String>,
    /// Keys of a connector tool's input that name the recipient.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub target_input: Vec<String>,
    /// `allow` exempts what this rule matches.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
    /// A name the human sorts grants by.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Keys a newer harness knows and this one does not.
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            id: String::new(),
            scenario: String::new(),
            scope: String::new(),
            reason: String::new(),
            command: None,
            detect: None,
            unless: None,
            tool: None,
            path: Vec::new(),
            standing: None,
            target: Vec::new(),
            target_input: Vec::new(),
            decision: None,
            label: None,
            rest: Map::new(),
        }
    }
}

/// What cannot be undone in one kind of way.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scenario {
    pub title: String,
    pub about: String,
    /// `ask` (the default), `deny` (never, even with a grant) or `allow` (undoable on this engineer).
    pub mode: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for Scenario {
    fn default() -> Self {
        Self {
            title: String::new(),
            about: String::new(),
            mode: "ask".to_string(),
            rest: Map::new(),
        }
    }
}

/// A policy file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    pub defaults: PolicyDefaults,
    /// By name: `money`, `external-message`, `data-loss`, `exposure`, `publish`, `access`, `shared-change`, `owner-decision`, and the engineer's own.
    pub scenario: BTreeMap<String, Scenario>,
    pub rule: Vec<Rule>,
    /// Ids of built-in rules switched off.
    pub disable: Vec<String>,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            defaults: PolicyDefaults::default(),
            scenario: BTreeMap::new(),
            rule: Vec::new(),
            disable: Vec::new(),
            rest: Map::new(),
        }
    }
}

/// The thresholds that hold for every scenario unless one says otherwise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PolicyDefaults {
    /// Consecutive approvals of the same (scenario, scope, project) after which the approval becomes a standing grant. 0 = never: always ask.
    pub auto_after: i64,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for PolicyDefaults {
    fn default() -> Self {
        Self {
            auto_after: 3,
            rest: Map::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_policy_parses_with_every_rule_intact() {
        let policy: Policy =
            toml::from_str(crate::data::POLICY_DEFAULT).expect("policy.default.toml");
        assert_eq!(
            policy.rule.len(),
            33,
            "the number of built-in tripwires is a documented fact"
        );
        assert_eq!(policy.scenario.len(), 8);
        assert_eq!(policy.defaults.auto_after, 3);
        let mail = policy
            .rule
            .iter()
            .find(|r| r.id == "external-message.mail")
            .unwrap();
        assert_eq!(mail.standing.as_deref(), Some("target"));
        assert_eq!(mail.target.len(), 1);
        let webhook = policy
            .rule
            .iter()
            .find(|r| r.id == "external-message.chat-webhook")
            .unwrap();
        assert_eq!(webhook.target.len(), 2, "a target may be a list");
        assert!(policy.rule.iter().filter(|r| r.detect.is_some()).count() >= 5);
        assert!(policy
            .rule
            .iter()
            .all(|r| !r.id.is_empty() && !r.reason.is_empty() && !r.scope.is_empty()));
    }

    #[test]
    fn a_rule_keeps_what_it_does_not_name() {
        let rule: Rule =
            toml::from_str("id = 'x'\nscenario = 'money'\ncommand = '^pay'\nnotify = 'urgent'\n")
                .unwrap();
        assert_eq!(
            rule.rest.get("notify").and_then(Value::as_str),
            Some("urgent")
        );
        let bad = toml::from_str::<Rule>("id = 'x'\ncommand = 3\n");
        assert!(bad.is_err());
    }
}
