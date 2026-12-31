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

use super::{Fact, Fingerprint, TaskBinding};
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
        write!(
            f,
            "{} {} wanted, found {}",
            self.key, self.wanted, self.found
        )
    }
}

/// The keys a constraint table may hold that choose its kind. Exactly one per table.
const KINDS: [&str; 8] = [
    "equals",
    "one_of",
    "at_least_version",
    "bound",
    "at_least",
    "isolate",
    "claim",
    "within_s",
];

/// The keys that only qualify a kind, and the kind each belongs to.
const MODIFIERS: [(&str, &str); 4] = [
    ("premise", "claim"),
    ("fresh_days", "at_least"),
    ("fresh_s", "at_least"),
    ("until", "within_s"),
];

impl Spec {
    /// The spec of a `[dod.item.env]` table. A bare string is equality; a table takes exactly one of
    /// `equals`, `one_of`, `at_least_version`, `bound = "task"`, `at_least` (with optional
    /// `fresh_days` or `fresh_s`), `isolate = "task"`, `claim = true` (with optional `premise`),
    /// `within_s` with `until`. Anything else is refused with the key named.
    ///
    /// Rules come in the order the table was written (`serde_json` keeps insertion order here). A key
    /// is letters, digits, `.`, `_` and `-`; only `bound` takes a `prefix.*` pattern, and it must.
    pub fn parse(table: &serde_json::Map<String, Value>) -> Result<Spec> {
        let mut rules = Vec::new();
        for (key, value) in table {
            let constraint = match value {
                Value::String(text) => Constraint::Equals {
                    value: text.clone(),
                },
                Value::Object(fields) => parse_constraint(key, fields)?,
                other => crate::bail!(
                    "env key {key:?}: wanted a string or a table, found {}",
                    type_name(other)
                ),
            };
            check_key(key, matches!(constraint, Constraint::BoundToTask))?;
            rules.push(Rule {
                key: key.clone(),
                constraint,
            });
        }
        Ok(Spec { rules })
    }

    /// The spec of `on = { hw = "B" }`: equality on each key, in key order. Never fails.
    pub fn from_on(on: &BTreeMap<String, String>) -> Spec {
        Spec {
            rules: on
                .iter()
                .map(|(key, value)| Rule {
                    key: key.clone(),
                    constraint: Constraint::Equals {
                        value: value.clone(),
                    },
                })
                .collect(),
        }
    }

    /// The fact keys a provider must read for this spec: every key of every rule except windows;
    /// a `prefix.*` pattern stays as written (the provider expands it). `Claimed` with a premise adds
    /// `<key>.<premise>`. Each key once, in the order of the rules.
    pub fn keys_to_read(&self) -> Vec<String> {
        let mut keys: Vec<String> = Vec::new();
        let mut add = |key: String| {
            if !keys.contains(&key) {
                keys.push(key);
            }
        };
        for rule in &self.rules {
            match &rule.constraint {
                Constraint::Window { .. } => {}
                Constraint::Claimed {
                    premise: Some(premise),
                } => {
                    add(rule.key.clone());
                    add(format!("{}.{}", rule.key, premise));
                }
                _ => add(rule.key.clone()),
            }
        }
        keys
    }

    /// The cells of the matrix: one spec per combination of `OneOf` values, each `OneOf` replaced by
    /// `Equals`. A spec with no `OneOf` is one cell, itself. Cells in a stable order: the first
    /// `OneOf` rule varies slowest, each rule's values in the order written.
    pub fn expand(&self) -> Vec<Spec> {
        let mut cells: Vec<Vec<Rule>> = vec![Vec::new()];
        for rule in &self.rules {
            match &rule.constraint {
                Constraint::OneOf { values } => {
                    cells = cells
                        .iter()
                        .flat_map(|cell| {
                            values.iter().map(move |value| {
                                let mut next = cell.clone();
                                next.push(Rule {
                                    key: rule.key.clone(),
                                    constraint: Constraint::Equals {
                                        value: value.clone(),
                                    },
                                });
                                next
                            })
                        })
                        .collect();
                }
                _ => cells.iter_mut().for_each(|cell| cell.push(rule.clone())),
            }
        }
        cells.into_iter().map(|rules| Spec { rules }).collect()
    }

    /// What `fingerprint` fails of this spec, given the task. Windows are skipped (they are checked by
    /// observing, after the run). `now` is RFC 3339 UTC, for `fresh_s`. `claimed` is the set of keys
    /// held under a claim on this task's ledger. Empty when every rule holds.
    ///
    /// A fact nobody read (provider `declared`, or none) satisfies no rule.
    pub fn check(
        &self,
        fingerprint: &Fingerprint,
        task: &TaskBinding,
        task_id: &str,
        claimed: &[String],
        now: &str,
    ) -> Vec<Mismatch> {
        let mut out = Vec::new();
        for rule in &self.rules {
            let key = &rule.key;
            let wanted = wanted_of(&rule.constraint, task_id);
            let miss = |key: &str, wanted: &str, found: String| Mismatch {
                key: key.to_string(),
                wanted: wanted.to_string(),
                found,
            };
            match &rule.constraint {
                Constraint::Window { .. } => {}
                Constraint::BoundToTask => {
                    let prefix = key.strip_suffix('*').unwrap_or(key);
                    let mut any = false;
                    for (fact_key, fact) in fingerprint
                        .range(prefix.to_string()..)
                        .take_while(|(k, _)| k.starts_with(prefix))
                    {
                        any = true;
                        let repo = fact_key.rsplit('.').next().unwrap_or(fact_key);
                        // A repository the task did not change is not bound: any version shows the task.
                        let Some(head) = task.heads.get(repo) else {
                            continue;
                        };
                        if !fact.is_read() {
                            out.push(miss(fact_key, head, declared(fact)));
                        } else if task.dirty.contains(repo) {
                            out.push(miss(
                                fact_key,
                                head,
                                format!("{} (the task has uncommitted changes in {repo}: no deployment runs them)", fact.value),
                            ));
                        } else if !same_commit(&fact.value, head) {
                            out.push(miss(fact_key, head, fact.value.clone()));
                        }
                    }
                    if !any {
                        out.push(miss(key, &wanted, "nothing read".to_string()));
                    }
                }
                constraint => {
                    let Some(fact) = fingerprint.get(key) else {
                        out.push(miss(key, &wanted, "nothing read".to_string()));
                        continue;
                    };
                    if !fact.is_read() {
                        out.push(miss(key, &wanted, declared(fact)));
                        continue;
                    }
                    if let Some(found) = fails(constraint, fact, task_id, now) {
                        out.push(miss(key, &wanted, found));
                        continue;
                    }
                    if let Constraint::Claimed { premise } = constraint {
                        if !claimed.contains(key) {
                            out.push(miss(
                                key,
                                &wanted,
                                format!("{} (not claimed on this task's ledger)", fact.value),
                            ));
                            continue;
                        }
                        if let Some(premise) = premise {
                            let premise_key = format!("{key}.{premise}");
                            match fingerprint.get(&premise_key) {
                                None => {
                                    out.push(miss(&premise_key, "true", "nothing read".to_string()))
                                }
                                Some(fact) if !fact.is_read() => {
                                    out.push(miss(&premise_key, "true", declared(fact)))
                                }
                                Some(fact) if fact.value != "true" => {
                                    out.push(miss(&premise_key, "true", fact.value.clone()))
                                }
                                Some(_) => {}
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// One line for messages and the cache key: `ext.supplier=sandbox, code.* bound to the task, …`,
    /// stable for equal specs. For a spec of equalities only it is `key=value, …`, as `on` was always
    /// written (`tasks::wanted_text`).
    pub fn describe(&self) -> String {
        self.rules
            .iter()
            .map(describe_rule)
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The windows of this spec, `(key, within_s, until)`.
    pub fn windows(&self) -> Vec<(String, u64, String)> {
        self.rules
            .iter()
            .filter_map(|rule| match &rule.constraint {
                Constraint::Window { within_s, until } => {
                    Some((rule.key.clone(), *within_s, until.clone()))
                }
                _ => None,
            })
            .collect()
    }
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "nothing",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "a table",
    }
}

fn is_key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
}

/// A fact key: letters, digits, `.`, `_`, `-`. A `bound` rule's key is `prefix.*` and nothing else.
fn check_key(key: &str, bound: bool) -> Result<()> {
    if bound {
        match key.strip_suffix(".*") {
            Some(prefix) if !prefix.is_empty() && prefix.chars().all(is_key_char) => Ok(()),
            _ => crate::bail!("env key {key:?}: `bound` takes a pattern `prefix.*` of letters, digits, `.`, `_` and `-`"),
        }
    } else if key.is_empty() || !key.chars().all(is_key_char) {
        if key.ends_with('*') {
            crate::bail!("env key {key:?}: only `bound` takes a `prefix.*` pattern");
        }
        crate::bail!("env key {key:?}: a key is letters, digits, `.`, `_` and `-`")
    } else {
        Ok(())
    }
}

fn string_field<'a>(key: &str, name: &str, value: &'a Value) -> Result<&'a str> {
    match value {
        Value::String(text) => Ok(text),
        other => crate::bail!(
            "env key {key:?}: `{name}` wants a string, found {}",
            type_name(other)
        ),
    }
}

fn integer_field(key: &str, name: &str, value: &Value) -> Result<u64> {
    match value.as_u64() {
        Some(n) => Ok(n),
        None => crate::bail!(
            "env key {key:?}: `{name}` wants a whole number of 0 or more, found {value}"
        ),
    }
}

fn version_segments(text: &str) -> Option<Vec<u64>> {
    text.split('.')
        .map(|segment| segment.parse::<u64>().ok())
        .collect()
}

fn parse_constraint(key: &str, fields: &serde_json::Map<String, Value>) -> Result<Constraint> {
    for name in fields.keys() {
        if !KINDS.contains(&name.as_str()) && !MODIFIERS.iter().any(|(m, _)| m == name) {
            crate::bail!(
                "env key {key:?}: unknown `{name}`; a constraint is one of {} (with `premise`, `fresh_days`, `fresh_s` or `until`)",
                KINDS.join(", ")
            );
        }
    }
    let kinds: Vec<&str> = fields
        .keys()
        .map(String::as_str)
        .filter(|name| KINDS.contains(name))
        .collect();
    let kind = match kinds[..] {
        [kind] => kind,
        [] => crate::bail!(
            "env key {key:?}: no constraint; wanted one of {}",
            KINDS.join(", ")
        ),
        _ => crate::bail!(
            "env key {key:?}: two constraints ({}); a key takes one",
            kinds.join(", ")
        ),
    };
    for (modifier, owner) in MODIFIERS {
        if fields.contains_key(modifier) && owner != kind {
            crate::bail!("env key {key:?}: `{modifier}` goes with `{owner}`, not `{kind}`");
        }
    }
    let value = &fields[kind];
    Ok(match kind {
        "equals" => Constraint::Equals {
            value: string_field(key, kind, value)?.to_string(),
        },
        "one_of" => {
            let Value::Array(items) = value else {
                crate::bail!(
                    "env key {key:?}: `one_of` wants an array of strings, found {}",
                    type_name(value)
                );
            };
            if items.is_empty() {
                crate::bail!("env key {key:?}: `one_of` is empty");
            }
            let values = items
                .iter()
                .map(|item| string_field(key, kind, item).map(str::to_string))
                .collect::<Result<Vec<_>>>()?;
            Constraint::OneOf { values }
        }
        "at_least_version" => {
            let version = string_field(key, kind, value)?;
            if version_segments(version).is_none() {
                crate::bail!("env key {key:?}: `at_least_version` wants a dotted number such as 2.1, found {version:?}");
            }
            Constraint::AtLeastVersion {
                version: version.to_string(),
            }
        }
        "bound" => match string_field(key, kind, value)? {
            "task" => Constraint::BoundToTask,
            other => crate::bail!("env key {key:?}: `bound` takes \"task\", found {other:?}"),
        },
        "isolate" => match string_field(key, kind, value)? {
            "task" => Constraint::Isolated,
            other => crate::bail!("env key {key:?}: `isolate` takes \"task\", found {other:?}"),
        },
        "at_least" => {
            let Some(count) = value.as_f64() else {
                crate::bail!(
                    "env key {key:?}: `at_least` wants a number, found {}",
                    type_name(value)
                );
            };
            let fresh_s = match (fields.get("fresh_days"), fields.get("fresh_s")) {
                (Some(_), Some(_)) => {
                    crate::bail!("env key {key:?}: `fresh_days` and `fresh_s` both given; give one")
                }
                (Some(days), None) => {
                    Some(integer_field(key, "fresh_days", days)?.saturating_mul(86_400))
                }
                (None, Some(seconds)) => Some(integer_field(key, "fresh_s", seconds)?),
                (None, None) => None,
            };
            Constraint::AtLeast { count, fresh_s }
        }
        "claim" => {
            if value != &Value::Bool(true) {
                crate::bail!("env key {key:?}: `claim` takes true, found {value}");
            }
            let premise = match fields.get("premise") {
                None => None,
                Some(premise) => {
                    let premise = string_field(key, "premise", premise)?;
                    if premise.is_empty() || !premise.chars().all(is_key_char) {
                        crate::bail!("env key {key:?}: `premise` is letters, digits, `.`, `_` and `-`, found {premise:?}");
                    }
                    Some(premise.to_string())
                }
            };
            Constraint::Claimed { premise }
        }
        "within_s" => {
            let within_s = match value.as_u64() {
                Some(n) if n > 0 => n,
                _ => crate::bail!("env key {key:?}: `within_s` wants a whole number of seconds above 0, found {value}"),
            };
            let Some(until) = fields.get("until") else {
                crate::bail!("env key {key:?}: `within_s` needs `until`, the condition observed");
            };
            Constraint::Window {
                within_s,
                until: string_field(key, "until", until)?.to_string(),
            }
        }
        _ => unreachable!("every kind is matched"),
    })
}

/// What a rule wants, as a mismatch names it.
fn wanted_of(constraint: &Constraint, task_id: &str) -> String {
    match constraint {
        Constraint::Equals { value } => value.clone(),
        Constraint::OneOf { values } => format!("one of {}", values.join("|")),
        Constraint::AtLeastVersion { version } => format!("at least version {version}"),
        Constraint::BoundToTask => "the task's commit".to_string(),
        Constraint::AtLeast {
            count,
            fresh_s: None,
        } => format!("at least {count}"),
        Constraint::AtLeast {
            count,
            fresh_s: Some(s),
        } => format!("at least {count}, read within {s}s"),
        Constraint::Isolated => format!("isolated to task {task_id}"),
        Constraint::Claimed { premise: None } => "claimed on this task's ledger".to_string(),
        Constraint::Claimed { premise: Some(p) } => {
            format!("claimed on this task's ledger (premise {p})")
        }
        Constraint::Window { within_s, until } => format!("within {within_s}s until {until}"),
    }
}

/// A deployed commit names the task's when it is the full commit, or an abbreviation of it of at
/// least seven hexadecimal digits (as image tags carry it).
fn same_commit(found: &str, head: &str) -> bool {
    found == head
        || (found.len() >= 7
            && found.chars().all(|c| c.is_ascii_hexdigit())
            && head.starts_with(found))
}

fn declared(fact: &Fact) -> String {
    format!("{} (declared, not read)", fact.value)
}

/// Why a read fact fails a single-key rule, as the `found` of the mismatch; `None` when it holds.
/// `Claimed` holds here: its ledger and premise are checked by the caller.
fn fails(constraint: &Constraint, fact: &Fact, task_id: &str, now: &str) -> Option<String> {
    let value = &fact.value;
    let holds = match constraint {
        Constraint::Equals { value: wanted } => value == wanted,
        Constraint::OneOf { values } => values.contains(value),
        Constraint::AtLeastVersion { version } => {
            match (version_segments(value), version_segments(version)) {
                (Some(found), Some(wanted)) => {
                    let width = found.len().max(wanted.len());
                    let pad = |v: &[u64]| {
                        (0..width)
                            .map(|i| v.get(i).copied().unwrap_or(0))
                            .collect::<Vec<_>>()
                    };
                    pad(&found) >= pad(&wanted)
                }
                _ => return Some(format!("{value} (not a dotted version)")),
            }
        }
        Constraint::AtLeast { count, fresh_s } => {
            let Ok(number) = value.trim().parse::<f64>() else {
                return Some(format!("{value} (not a number)"));
            };
            if number < *count || number.is_nan() {
                return Some(value.clone());
            }
            if let Some(limit) = fresh_s {
                let (Ok(at), Ok(now)) = (
                    crate::util::parse_iso(&fact.at),
                    crate::util::parse_iso(now),
                ) else {
                    return Some(format!("{value} (read at an unknown time {:?})", fact.at));
                };
                let age = (now - at).num_seconds();
                if age > i64::try_from(*limit).unwrap_or(i64::MAX) {
                    return Some(format!("{value} (read {age}s ago at {})", fact.at));
                }
            }
            true
        }
        Constraint::Isolated => !task_id.is_empty() && value.contains(task_id),
        Constraint::Claimed { .. } => true,
        Constraint::BoundToTask | Constraint::Window { .. } => true,
    };
    if holds {
        None
    } else {
        Some(value.clone())
    }
}

fn describe_rule(rule: &Rule) -> String {
    let key = &rule.key;
    match &rule.constraint {
        Constraint::Equals { value } => format!("{key}={value}"),
        Constraint::OneOf { values } => format!("{key} one of {}", values.join("|")),
        Constraint::AtLeastVersion { version } => format!("{key} at least version {version}"),
        Constraint::BoundToTask => format!("{key} bound to the task"),
        Constraint::AtLeast {
            count,
            fresh_s: None,
        } => format!("{key} at least {count}"),
        Constraint::AtLeast {
            count,
            fresh_s: Some(s),
        } => format!("{key} at least {count} (fresh {s}s)"),
        Constraint::Isolated => format!("{key} isolated to the task"),
        Constraint::Claimed { premise: None } => format!("{key} claimed"),
        Constraint::Claimed { premise: Some(p) } => format!("{key} claimed (premise {p})"),
        Constraint::Window { within_s, until } => format!("{key} within {within_s}s until {until}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spec(value: Value) -> Spec {
        Spec::parse(value.as_object().expect("a table")).expect("a valid spec")
    }

    fn refusal(value: Value) -> String {
        match Spec::parse(value.as_object().expect("a table")) {
            Ok(spec) => panic!("parsed {spec:?}"),
            Err(error) => error.to_string(),
        }
    }

    fn read(value: &str) -> Fact {
        Fact {
            value: value.to_string(),
            provider: "local".to_string(),
            at: "2026-12-25T12:00:00Z".to_string(),
            ..Fact::default()
        }
    }

    fn prints(facts: &[(&str, Fact)]) -> Fingerprint {
        facts
            .iter()
            .map(|(key, fact)| (key.to_string(), fact.clone()))
            .collect()
    }

    fn task(heads: &[(&str, &str)]) -> TaskBinding {
        TaskBinding {
            heads: heads
                .iter()
                .map(|(r, c)| (r.to_string(), c.to_string()))
                .collect(),
            ..TaskBinding::default()
        }
    }

    const NOW: &str = "2026-12-25T13:00:00Z";

    fn check(spec: &Spec, fingerprint: &Fingerprint) -> Vec<Mismatch> {
        spec.check(
            fingerprint,
            &task(&[("search", "abc"), ("order", "def")]),
            "t42",
            &[],
            NOW,
        )
    }

    fn found(spec: &Spec, fingerprint: &Fingerprint) -> Vec<String> {
        check(spec, fingerprint)
            .into_iter()
            .map(|m| format!("{}: {}", m.key, m.found))
            .collect()
    }

    #[test]
    fn every_kind_parses_in_the_order_written() {
        let parsed = spec(json!({
            "ext.supplier": { "equals": "sandbox" },
            "client.app": { "one_of": ["oldest-supported", "latest"] },
            "code.*": { "bound": "task" },
            "data.x": { "at_least": 1, "fresh_days": 1 },
            "route.lane": { "isolate": "task" },
            "identity.s": { "claim": true, "premise": "addon_enabled" },
            "client.fw": { "at_least_version": "2.1" },
            "observe.order": { "within_s": 300, "until": "addon present" },
            "hw": "B",
        }));
        let keys: Vec<&str> = parsed.rules.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "ext.supplier",
                "client.app",
                "code.*",
                "data.x",
                "route.lane",
                "identity.s",
                "client.fw",
                "observe.order",
                "hw"
            ]
        );
        assert_eq!(
            parsed.rules[3].constraint,
            Constraint::AtLeast {
                count: 1.0,
                fresh_s: Some(86_400)
            }
        );
        assert_eq!(
            parsed.rules[8].constraint,
            Constraint::Equals {
                value: "B".to_string()
            }
        );
        assert_eq!(
            parsed.describe(),
            "ext.supplier=sandbox, client.app one of oldest-supported|latest, code.* bound to the task, \
             data.x at least 1 (fresh 86400s), route.lane isolated to the task, identity.s claimed (premise addon_enabled), \
             client.fw at least version 2.1, observe.order within 300s until addon present, hw=B"
        );
    }

    #[test]
    fn fresh_s_is_taken_as_seconds() {
        let parsed = spec(json!({ "data.x": { "at_least": 2.5, "fresh_s": 60 } }));
        assert_eq!(
            parsed.rules[0].constraint,
            Constraint::AtLeast {
                count: 2.5,
                fresh_s: Some(60)
            }
        );
    }

    #[test]
    fn an_unknown_key_in_a_constraint_is_refused_with_the_key_named() {
        let message = refusal(json!({ "ext.supplier": { "equal": "sandbox" } }));
        assert!(
            message.contains("ext.supplier") && message.contains("unknown `equal`"),
            "{message}"
        );
    }

    #[test]
    fn two_kinds_in_one_table_are_refused() {
        let message = refusal(json!({ "client.app": { "equals": "a", "one_of": ["a"] } }));
        assert!(
            message.contains("client.app") && message.contains("two constraints"),
            "{message}"
        );
    }

    #[test]
    fn a_table_with_no_kind_is_refused() {
        let message = refusal(json!({ "identity.s": { "premise": "x" } }));
        assert!(
            message.contains("identity.s") && message.contains("no constraint"),
            "{message}"
        );
    }

    #[test]
    fn a_wrong_type_is_refused() {
        for (table, says) in [
            (json!({ "a.b": 3 }), "a string or a table"),
            (json!({ "a.b": { "equals": 3 } }), "`equals` wants a string"),
            (
                json!({ "a.b": { "one_of": "x" } }),
                "`one_of` wants an array",
            ),
            (
                json!({ "a.b": { "one_of": ["x", 1] } }),
                "`one_of` wants a string",
            ),
            (json!({ "a.b": { "one_of": [] } }), "`one_of` is empty"),
            (
                json!({ "a.b": { "at_least": "1" } }),
                "`at_least` wants a number",
            ),
            (
                json!({ "a.b": { "at_least": 1, "fresh_days": -1 } }),
                "`fresh_days` wants a whole number",
            ),
            (
                json!({ "a.b": { "at_least_version": "2.x" } }),
                "dotted number",
            ),
            (
                json!({ "a.b": { "isolate": "everyone" } }),
                "`isolate` takes \"task\"",
            ),
            (json!({ "a.b": { "claim": false } }), "`claim` takes true"),
            (json!({ "a.b": { "within_s": 0, "until": "x" } }), "above 0"),
        ] {
            let message = refusal(table);
            assert!(
                message.contains("a.b") && message.contains(says),
                "{message} should say {says}"
            );
        }
    }

    #[test]
    fn a_modifier_without_its_kind_is_refused() {
        for (table, says) in [
            (json!({ "a.b": { "within_s": 10 } }), "needs `until`"),
            (
                json!({ "a.b": { "equals": "x", "until": "y" } }),
                "`until` goes with `within_s`",
            ),
            (
                json!({ "a.b": { "isolate": "task", "fresh_s": 1 } }),
                "`fresh_s` goes with `at_least`",
            ),
            (
                json!({ "a.b": { "at_least": 1, "premise": "p" } }),
                "`premise` goes with `claim`",
            ),
            (
                json!({ "a.b": { "at_least": 1, "fresh_s": 1, "fresh_days": 1 } }),
                "both given",
            ),
        ] {
            let message = refusal(table);
            assert!(message.contains(says), "{message} should say {says}");
        }
    }

    #[test]
    fn a_key_outside_the_alphabet_is_refused() {
        assert!(refusal(json!({ "a b": "x" })).contains("letters, digits"));
        assert!(refusal(json!({ "code.*": "x" })).contains("only `bound`"));
        assert!(refusal(json!({ "code": { "bound": "task" } })).contains("`prefix.*`"));
        assert!(refusal(json!({ "*": { "bound": "task" } })).contains("`prefix.*`"));
    }

    #[test]
    fn keys_to_read_skip_windows_keep_patterns_and_add_premises() {
        let parsed = spec(json!({
            "code.*": { "bound": "task" },
            "identity.s": { "claim": true, "premise": "addon_enabled" },
            "observe.order": { "within_s": 300, "until": "x" },
            "hw": "B",
        }));
        assert_eq!(
            parsed.keys_to_read(),
            ["code.*", "identity.s", "identity.s.addon_enabled", "hw"]
        );
        assert_eq!(
            parsed.windows(),
            [("observe.order".to_string(), 300, "x".to_string())]
        );
    }

    #[test]
    fn a_spec_with_no_one_of_expands_to_itself() {
        let parsed = spec(json!({ "hw": "B" }));
        assert_eq!(parsed.expand(), [parsed.clone()]);
        assert_eq!(Spec::default().expand(), [Spec::default()]);
    }

    #[test]
    fn one_one_of_expands_to_a_cell_per_value_in_written_order() {
        let cells = spec(json!({ "hw": "B", "client.app": { "one_of": ["old", "new"] } })).expand();
        let described: Vec<String> = cells.iter().map(Spec::describe).collect();
        assert_eq!(described, ["hw=B, client.app=old", "hw=B, client.app=new"]);
    }

    #[test]
    fn two_one_ofs_expand_to_their_product_with_the_first_varying_slowest() {
        let cells =
            spec(json!({ "a.x": { "one_of": ["1", "2"] }, "b.y": { "one_of": ["p", "q", "r"] } }))
                .expand();
        let described: Vec<String> = cells.iter().map(Spec::describe).collect();
        assert_eq!(
            described,
            [
                "a.x=1, b.y=p",
                "a.x=1, b.y=q",
                "a.x=1, b.y=r",
                "a.x=2, b.y=p",
                "a.x=2, b.y=q",
                "a.x=2, b.y=r"
            ]
        );
    }

    #[test]
    fn equals_holds_on_the_value_and_fails_on_another() {
        let s = spec(json!({ "ext.supplier": "sandbox" }));
        assert!(check(&s, &prints(&[("ext.supplier", read("sandbox"))])).is_empty());
        let misses = check(&s, &prints(&[("ext.supplier", read("real"))]));
        assert_eq!(
            misses[0].to_string(),
            "ext.supplier sandbox wanted, found real"
        );
    }

    #[test]
    fn an_absent_key_is_nothing_read() {
        let s = spec(json!({ "ext.supplier": "sandbox" }));
        assert_eq!(
            found(&s, &Fingerprint::new()),
            ["ext.supplier: nothing read"]
        );
    }

    #[test]
    fn one_of_holds_on_a_listed_value_only() {
        let s = spec(json!({ "client.app": { "one_of": ["old", "new"] } }));
        assert!(check(&s, &prints(&[("client.app", read("new"))])).is_empty());
        assert_eq!(
            found(&s, &prints(&[("client.app", read("beta"))])),
            ["client.app: beta"]
        );
    }

    #[test]
    fn a_version_is_compared_segment_by_segment() {
        let s = spec(json!({ "client.fw": { "at_least_version": "2.9" } }));
        for good in ["2.9", "2.10", "3", "2.9.0.1"] {
            assert!(
                check(&s, &prints(&[("client.fw", read(good))])).is_empty(),
                "{good}"
            );
        }
        for bad in ["2.8", "1.99", "2"] {
            assert_eq!(
                found(&s, &prints(&[("client.fw", read(bad))])),
                [format!("client.fw: {bad}")]
            );
        }
        assert_eq!(
            found(&s, &prints(&[("client.fw", read("2.9-beta"))])),
            ["client.fw: 2.9-beta (not a dotted version)"]
        );
    }

    #[test]
    fn bound_holds_when_every_code_key_runs_the_task_commit() {
        let s = spec(json!({ "code.*": { "bound": "task" } }));
        let good = prints(&[
            ("code.search", read("abc")),
            ("code.order", read("def")),
            ("config.x", read("1")),
        ]);
        assert!(check(&s, &good).is_empty());
        let stale = prints(&[("code.search", read("abc")), ("code.order", read("old"))]);
        let misses = check(&s, &stale);
        assert_eq!(misses.len(), 1);
        assert_eq!(
            (
                misses[0].key.as_str(),
                misses[0].wanted.as_str(),
                misses[0].found.as_str()
            ),
            ("code.order", "def", "old")
        );
    }

    #[test]
    fn bound_leaves_a_repository_the_task_did_not_change_free() {
        let s = spec(json!({ "code.*": { "bound": "task" } }));
        assert!(found(&s, &prints(&[("code.billing", read("abc"))])).is_empty());
    }

    #[test]
    fn bound_takes_an_abbreviated_commit_as_an_image_tag_carries_it() {
        let s = spec(json!({ "code.*": { "bound": "task" } }));
        let head = "abc1234def5678";
        let binding = task(&[("search", head)]);
        let check = |value: &str| {
            s.check(
                &prints(&[("code.search", read(value))]),
                &binding,
                "t42",
                &[],
                NOW,
            )
        };
        assert!(check("abc1234").is_empty());
        assert!(check(head).is_empty());
        assert_eq!(check("abc12").len(), 1, "too short to name a commit");
        assert_eq!(
            check("abc1234 (baseline staging)").len(),
            1,
            "the baseline is not the task's lane"
        );
    }

    #[test]
    fn bound_fails_on_a_repository_with_uncommitted_changes() {
        let s = spec(json!({ "code.*": { "bound": "task" } }));
        let mut binding = task(&[("search", "abc1234")]);
        binding.dirty.insert("search".to_string());
        let missed = s.check(
            &prints(&[("code.search", read("abc1234"))]),
            &binding,
            "t42",
            &[],
            NOW,
        );
        assert_eq!(missed.len(), 1);
        assert!(
            missed[0].found.contains("uncommitted changes in search"),
            "{}",
            missed[0]
        );
    }

    #[test]
    fn bound_fails_when_no_key_matches_the_pattern() {
        let s = spec(json!({ "code.*": { "bound": "task" } }));
        assert_eq!(
            found(
                &s,
                &prints(&[("codex", read("abc")), ("config.x", read("1"))])
            ),
            ["code.*: nothing read"]
        );
    }

    #[test]
    fn at_least_holds_on_a_number_at_or_above_the_count() {
        let s = spec(json!({ "data.x": { "at_least": 2 } }));
        assert!(check(&s, &prints(&[("data.x", read("2"))])).is_empty());
        assert!(check(&s, &prints(&[("data.x", read("7.5"))])).is_empty());
        assert_eq!(found(&s, &prints(&[("data.x", read("1"))])), ["data.x: 1"]);
        assert_eq!(
            found(&s, &prints(&[("data.x", read("many"))])),
            ["data.x: many (not a number)"]
        );
    }

    #[test]
    fn at_least_with_fresh_s_fails_on_a_fact_read_too_long_ago() {
        let s = spec(json!({ "data.x": { "at_least": 1, "fresh_s": 3600 } }));
        // read() is an hour before NOW: exactly at the limit holds.
        assert!(check(&s, &prints(&[("data.x", read("5"))])).is_empty());
        let old = Fact {
            at: "2026-12-25T11:59:59Z".to_string(),
            ..read("5")
        };
        assert_eq!(
            found(&s, &prints(&[("data.x", old)])),
            ["data.x: 5 (read 3601s ago at 2026-12-25T11:59:59Z)"]
        );
        let undated = Fact {
            at: String::new(),
            ..read("5")
        };
        assert_eq!(
            found(&s, &prints(&[("data.x", undated)])),
            ["data.x: 5 (read at an unknown time \"\")"]
        );
    }

    #[test]
    fn isolated_holds_on_a_value_naming_the_task() {
        let s = spec(json!({ "route.lane": { "isolate": "task" } }));
        assert!(check(&s, &prints(&[("route.lane", read("lane-t42"))])).is_empty());
        let misses = check(&s, &prints(&[("route.lane", read("shared"))]));
        assert_eq!(
            misses[0].to_string(),
            "route.lane isolated to task t42 wanted, found shared"
        );
    }

    #[test]
    fn claimed_holds_only_under_a_claim_and_with_its_premise() {
        let s = spec(json!({ "identity.s": { "claim": true, "premise": "addon_enabled" } }));
        let facts = prints(&[
            ("identity.s", read("acct-1")),
            ("identity.s.addon_enabled", read("true")),
        ]);
        let claimed = ["identity.s".to_string()];
        let heads = task(&[]);
        assert!(s.check(&facts, &heads, "t42", &claimed, NOW).is_empty());

        let unclaimed = s.check(&facts, &heads, "t42", &[], NOW);
        assert_eq!(
            unclaimed[0].found,
            "acct-1 (not claimed on this task's ledger)"
        );

        let off = prints(&[
            ("identity.s", read("acct-1")),
            ("identity.s.addon_enabled", read("false")),
        ]);
        let misses = s.check(&off, &heads, "t42", &claimed, NOW);
        assert_eq!(
            misses[0].to_string(),
            "identity.s.addon_enabled true wanted, found false"
        );

        let missing = prints(&[("identity.s", read("acct-1"))]);
        assert_eq!(
            s.check(&missing, &heads, "t42", &claimed, NOW)[0].found,
            "nothing read"
        );
    }

    #[test]
    fn claimed_without_a_premise_needs_only_the_claim() {
        let s = spec(json!({ "identity.s": { "claim": true } }));
        let facts = prints(&[("identity.s", read("acct-1"))]);
        assert!(s
            .check(&facts, &task(&[]), "t42", &["identity.s".to_string()], NOW)
            .is_empty());
    }

    #[test]
    fn a_declared_fact_satisfies_no_rule() {
        let declared = |value: &str| Fact {
            value: value.to_string(),
            provider: "declared".to_string(),
            ..Fact::default()
        };
        let s = spec(json!({
            "hw": "B",
            "client.app": { "one_of": ["B"] },
            "route.lane": { "isolate": "task" },
            "code.*": { "bound": "task" },
        }));
        let facts = prints(&[
            ("hw", declared("B")),
            ("client.app", declared("B")),
            ("route.lane", declared("t42")),
            ("code.search", declared("abc")),
        ]);
        assert_eq!(
            found(&s, &facts),
            [
                "hw: B (declared, not read)",
                "client.app: B (declared, not read)",
                "route.lane: t42 (declared, not read)",
                "code.search: abc (declared, not read)",
            ]
        );
    }

    #[test]
    fn windows_are_not_checked_before_the_run() {
        let s = spec(json!({ "observe.order": { "within_s": 300, "until": "addon present" } }));
        assert!(check(&s, &Fingerprint::new()).is_empty());
    }

    #[test]
    fn a_spec_from_on_describes_itself_as_on_was_always_written() {
        let on: BTreeMap<String, String> = [("hw", "B"), ("env", "staging")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let described = Spec::from_on(&on).describe();
        assert_eq!(described, "env=staging, hw=B");
        assert_eq!(described, crate::tasks::wanted_text(&on));
    }
}
