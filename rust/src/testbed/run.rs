//! One run on a verifiable environment, end to end: read the facts a spec needs (through the local
//! `read` commands and the item's provider), so a check can be refused before it starts, and read
//! them again after it.
use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Value};

use super::protocol::{NeedsHuman, Op, Request};
use super::provider::{self, Manifest};
use super::{Fingerprint, TaskBinding};
use crate::util::{self, Result};

/// Where the facts of one item come from.
pub struct Sources<'a> {
    pub root: &'a Path,
    /// `key → command` for the built-in local provider.
    pub reads: &'a BTreeMap<String, String>,
    /// The item's provider, for every key `reads` does not cover.
    pub provider: Option<&'a Manifest>,
    pub task: &'a str,
}

/// The facts read, and what only a person can give if the provider said so.
#[derive(Debug, Default)]
pub struct Identified {
    pub fingerprint: Fingerprint,
    pub instance: String,
    pub needs_human: Option<NeedsHuman>,
}

/// The manifest named `name`, as [`provider::catalogue`] finds it from `root`.
pub fn find_provider(root: &Path, name: &str) -> Result<Manifest> {
    let (found, broken) = provider::catalogue(root);
    if let Some(manifest) = found.into_iter().find(|manifest| manifest.name == name) {
        return Ok(manifest);
    }
    let why = broken
        .iter()
        .find(|line| line.contains(name))
        .cloned()
        .unwrap_or_default();
    if why.is_empty() {
        crate::bail!("no provider `{name}`: add .harness/providers/{name}.toml")
    }
    crate::bail!("provider `{name}` does not load: {why}")
}

/// Read `keys`: those with a local command through it, the others through the provider, which is
/// told the matrix `cell` (empty outside a matrix). A key nobody can read is an error naming
/// `read.<key>`, so a value is never assumed.
pub fn identify(
    sources: &Sources,
    keys: &[String],
    cell: &BTreeMap<String, String>,
) -> Result<Identified> {
    identify_at(sources, keys, cell, "")
}
pub fn identify_at(
    sources: &Sources,
    keys: &[String],
    cell: &BTreeMap<String, String>,
    instance: &str,
) -> Result<Identified> {
    let (local, remote): (Vec<_>, Vec<_>) = keys
        .iter()
        .cloned()
        .partition(|key| sources.reads.contains_key(key));
    let mut out = Identified {
        fingerprint: provider::identify_local(sources.root, &local, sources.reads)?,
        ..Default::default()
    };
    if remote.is_empty() {
        return Ok(out);
    }
    let Some(manifest) = sources.provider else {
        let names: Vec<String> = remote.iter().map(|key| format!("read.{key}")).collect();
        crate::bail!("nothing reads {}: the item needs {} in .harness/project.toml, a command that prints the value so it is read and not stated, or a provider", remote.join(", "), names.join(", "));
    };
    let params = if cell.is_empty() {
        Value::Null
    } else {
        json!({ "cell": cell })
    };
    let response = provider::call(
        manifest,
        Op::Identify,
        Request {
            task: sources.task.to_string(),
            instance: instance.into(),
            keys: remote,
            params,
            ..Default::default()
        },
    )?;
    // `needs_human` is a refusal by the protocol (ok false): it is an answer, not a failure to read.
    if !response.ok
        && response.code.as_deref() == Some("needs_human")
        && response.needs_human.is_some()
    {
        out.needs_human = response.needs_human;
        return Ok(out);
    }
    if !response.ok {
        crate::bail!(
            "provider `{}` could not identify: {}",
            manifest.name,
            response
                .error
                .unwrap_or_else(|| "no reason given".to_string())
        );
    }
    out.needs_human = response.needs_human;
    if !instance.is_empty() && response.instances != [instance] {
        crate::bail!(
            "instance drift: expected {instance}, got {:?}",
            response.instances
        )
    }
    out.instance = response.instances.first().cloned().unwrap_or_default();
    for (key, mut fact) in response.facts {
        // A wildcard expansion or extra fact must respect the same ownership as an exact key.
        if sources.reads.contains_key(&key) {
            crate::bail!(
                "provider `{}` returned locally owned key `{key}`: read.{key} is its only source",
                manifest.name
            );
        }
        if fact.provider.is_empty() {
            fact.provider = manifest.name.clone();
        }
        if fact.at.is_empty() {
            fact.at = util::iso(util::now());
        }
        out.fingerprint.insert(key, fact);
    }
    Ok(out)
}

/// What the task under way gives `bound = "task"`: every repository under `root` the task changed
/// since its `baselines` (a new commit, or uncommitted changes), by the name of its directory. A task
/// with no baseline binds the repository at `root`, as if it had changed it.
pub fn binding(root: &Path, baselines: &[crate::tasks::Baseline]) -> TaskBinding {
    let mut out = TaskBinding::default();
    let name_of = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let mut places: Vec<(std::path::PathBuf, Option<&str>)> = baselines
        .iter()
        .map(|baseline| (root.join(&baseline.path), Some(baseline.head.as_str())))
        .collect();
    if places.is_empty() {
        places.push((root.to_path_buf(), None));
    }
    for (path, began) in places {
        let head = util::git_head(&path);
        if head.is_empty() {
            continue;
        }
        let dirty = util::git_status(&path).is_none_or(|entries| !entries.is_empty());
        let changed = began.is_none_or(|began| began != head);
        let name = name_of(&path);
        if dirty {
            out.dirty.insert(name.clone());
        }
        if changed || dirty {
            out.heads.insert(name, head);
        }
    }
    out
}

/// The environment a matrix cell's command runs with: `HARNESS_TESTBED_<KEY>=value`, the key upper
/// case with every character that is not a letter or digit as `_`.
/// One mismatch in words. An equality is said as `on` always said it, with how the value was found:
/// `hw=B wanted, found hw=A (read by `cat rev`)`; any other constraint as the spec says it.
pub fn mismatch_text(
    spec: &super::spec::Spec,
    miss: &super::spec::Mismatch,
    read: &BTreeMap<String, crate::evidence::UnderTest>,
) -> String {
    let equality = spec.rules.iter().any(|rule| {
        rule.key == miss.key && matches!(rule.constraint, super::spec::Constraint::Equals { .. })
    });
    match read.get(&miss.key) {
        Some(found) if equality => format!(
            "{}={} wanted, found {}",
            miss.key,
            miss.wanted,
            found.describe(&miss.key)
        ),
        _ => miss.to_string(),
    }
}

pub fn cell_env(cell: &BTreeMap<String, String>) -> Vec<(String, String)> {
    cell.iter()
        .map(|(key, value)| {
            let name: String = key
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() {
                        c.to_ascii_uppercase()
                    } else {
                        '_'
                    }
                })
                .collect();
            (format!("HARNESS_TESTBED_{name}"), value.clone())
        })
        .collect()
}

/// The values of a cell: the `Equals` rules that came from a `OneOf`, compared with the spec before
/// it was expanded.
pub fn cell_of(whole: &super::spec::Spec, cell: &super::spec::Spec) -> BTreeMap<String, String> {
    use super::spec::Constraint;
    whole
        .rules
        .iter()
        .zip(&cell.rules)
        .filter_map(|(was, is)| match (&was.constraint, &is.constraint) {
            (Constraint::OneOf { .. }, Constraint::Equals { value }) => {
                Some((is.key.clone(), value.clone()))
            }
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testbed::spec::{Constraint, Rule, Spec};

    #[test]
    fn a_cell_becomes_variables_a_check_can_read() {
        let cell = BTreeMap::from([("client.app".to_string(), "latest".to_string())]);
        assert_eq!(
            cell_env(&cell),
            vec![(
                "HARNESS_TESTBED_CLIENT_APP".to_string(),
                "latest".to_string()
            )]
        );
    }

    #[test]
    fn a_cell_is_what_a_one_of_was_narrowed_to() {
        let whole = Spec {
            rules: vec![
                Rule {
                    key: "client.app".into(),
                    constraint: Constraint::OneOf {
                        values: vec!["a".into(), "b".into()],
                    },
                },
                Rule {
                    key: "ext.push".into(),
                    constraint: Constraint::Equals {
                        value: "sandbox".into(),
                    },
                },
            ],
        };
        let mut cell = whole.clone();
        cell.rules[0].constraint = Constraint::Equals { value: "b".into() };
        assert_eq!(
            cell_of(&whole, &cell),
            BTreeMap::from([("client.app".to_string(), "b".to_string())])
        );
    }

    #[test]
    fn local_keys_stay_local_even_when_the_provider_expands_a_pattern() {
        use std::os::unix::fs::PermissionsExt;

        let home = crate::testutil::Home::new("testbed-routing-");
        let root = home.dir.path();
        let script = root.join("stub.sh");
        std::fs::write(
            &script,
            r#"#!/bin/sh
read -r request
case "$request" in
  *'"code.app"'*) exit 1 ;;
  *'"code.*"'*) echo '{"ok":true,"facts":{"code.app":{"value":"other"}}}' ;;
  *) echo '{"ok":true,"facts":{"route.lane":{"value":"blue"}}}' ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = root.join("stub.toml");
        std::fs::write(
            &path,
            "name = \"stub\"\ncommand = \"stub.sh\"\nops = [\"identify\"]\n",
        )
        .unwrap();
        let manifest = Manifest::load(&path).unwrap();
        let reads = BTreeMap::from([("code.app".into(), "printf local".into())]);
        let sources = Sources {
            root,
            reads: &reads,
            provider: Some(&manifest),
            task: "T-1",
        };
        let cell = BTreeMap::new();
        let mixed = identify(&sources, &["code.app".into(), "route.lane".into()], &cell).unwrap();
        assert_eq!(mixed.fingerprint["code.app"].value, "local");
        assert_eq!(mixed.fingerprint["route.lane"].provider, "stub");
        for keys in [
            vec!["code.app".into(), "code.*".into()],
            vec!["code.*".into()],
        ] {
            let error = identify(&sources, &keys, &cell).unwrap_err();
            assert!(error.message.contains("read.code.app"), "{}", error.message);
            assert!(error.message.contains("stub"));
        }
    }

    #[test]
    fn a_key_nobody_reads_is_refused_and_named() {
        let dir = std::env::temp_dir();
        let reads = BTreeMap::new();
        let sources = Sources {
            root: &dir,
            reads: &reads,
            provider: None,
            task: "T-1",
        };
        let error =
            identify(&sources, &["ext.supplier".to_string()], &BTreeMap::new()).unwrap_err();
        assert!(
            error.message.contains("read.ext.supplier"),
            "{}",
            error.message
        );
    }
}
