//! Only the released projection travels. A peer's assertion is never local evidence.
pub(crate) mod discover;
pub(crate) mod dispatch;
pub(crate) mod impact;
use crate::paths::{self, Project};
use crate::tasks::Task;
use crate::util::{self, HarnessError, Result};
use crate::{bail, team};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(default)]
pub(crate) struct Fact {
    pub id: String,
    pub subject: String,
    pub component: String,
    pub kind: String,
    pub object: String,
    pub target_component: String,
    pub resource: String,
    pub detail: String,
    pub version: String,
    pub environment: String,
    pub evidence: String,
    pub confidence: String,
    pub task: String,
    pub observed: String,
    pub owner: String,
    pub status: String,
    pub origin: String,
    pub visibility: String,
}
impl Fact {
    pub(crate) fn dependency(&self) -> bool {
        matches!(self.kind.as_str(), "api" | "depends")
    }
    pub(crate) fn touches(&self, id: &str) -> bool {
        self.subject == id || self.object == id
    }
    pub(crate) fn matches_scope(&self, v: &str, e: &str) -> bool {
        (v.is_empty() || self.version == v) && (e.is_empty() || self.environment == e)
    }
    // Compare fields in the hot scan loop without repeatedly serializing and
    // hashing the entire history. Keep these fields aligned with key().
    fn same_source(&self, other: &Self) -> bool {
        self.origin == other.origin
            && self.subject == other.subject
            && self.component == other.component
            && self.kind == other.kind
            && self.object == other.object
            && self.target_component == other.target_component
            && self.resource == other.resource
            && self.version == other.version
            && self.environment == other.environment
            && (self.kind != "other" || self.detail == other.detail)
    }
    fn key(&self) -> String {
        util::digest(
            &json!([
                self.subject,
                self.component,
                self.kind,
                self.object,
                self.target_component,
                self.resource,
                self.version,
                self.environment,
                self.origin,
                if self.kind == "other" {
                    &self.detail
                } else {
                    ""
                }
            ])
            .to_string(),
            32,
        )
    }
    fn projection(&self) -> Fact {
        Fact {
            evidence: String::new(),
            task: String::new(),
            owner: String::new(),
            ..self.clone()
        }
    }
    pub(crate) fn label(&self) -> String {
        let side = |s: &str, c: &str| {
            if c.is_empty() {
                s.to_string()
            } else {
                format!("{s}/{c}")
            }
        };
        format!(
            "{} {} -> {} {} [{} @ {}, {}]",
            side(&self.subject, &self.component),
            self.kind,
            side(&self.object, &self.target_component),
            self.resource,
            if self.version.is_empty() {
                "?"
            } else {
                &self.version
            },
            if self.environment.is_empty() {
                "?"
            } else {
                &self.environment
            },
            self.confidence
        )
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Store {
    pub facts: Vec<Fact>,
    pub assessments: Vec<impact::Assessment>,
}
fn file(home: &Path) -> PathBuf {
    home.join("relations/observations.json")
}
pub(crate) fn load(home: &Path) -> Result<Store> {
    match util::read_json(&file(home))? {
        None => Ok(Store::default()),
        Some(value) => serde_json::from_value(value)
            .map_err(|e| HarnessError::new(format!("relation index: {e}"))),
    }
}
pub(crate) fn edit<R>(home: &Path, work: impl FnOnce(&mut Store) -> Result<R>) -> Result<R> {
    let path = file(home);
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let mut store = load(home)?;
    let result = work(&mut store)?;
    util::write_json(&path, &json!(store), util::PRIVATE_MODE)?;
    Ok(result)
}
impl Store {
    fn add(&mut self, mut f: Fact) -> Result<(Fact, bool)> {
        if f.subject.is_empty() || f.object.trim().is_empty() || f.evidence.trim().is_empty() {
            bail!("a relation needs both endpoints and a source");
        }
        if !matches!(
            f.kind.as_str(),
            "api" | "depends" | "owns" | "uses" | "history" | "related" | "other"
        ) || !matches!(f.confidence.as_str(), "inferred" | "observed" | "confirmed")
        {
            bail!("use a base kind and an inferred, observed or confirmed confidence");
        }
        if f.visibility.is_empty() {
            f.visibility = "private".into();
        }
        if f.origin.is_empty() {
            f.origin = util::digest(&f.evidence, 32);
        }
        if f.visibility == "shared" {
            if !f.subject.starts_with("git:") || !f.object.starts_with("git:") {
                bail!("sharing needs two stable git identities");
            }
            let mut findings = vec![];
            crate::sensitive::scan_value("relation", &json!(f.projection()), &mut findings);
            if !findings.is_empty() {
                bail!("restricted content in relation summary");
            }
        }
        // A repeated or relayed observation is not a second independent source.
        if let Some(old) = self.facts.iter_mut().rev().find(|v| v.same_source(&f)) {
            if old.status == "withdrawn" && f.owner == "scan" {
                return Ok((old.clone(), false));
            }
            if old.status == "active" {
                if f.owner == "scan"
                    || (old.detail == f.detail
                        && old.confidence == f.confidence
                        && old.visibility == f.visibility)
                {
                    return Ok((old.clone(), false));
                }
                old.status = "superseded".into();
            }
        }
        let key = f.key();
        f.status = "active".into();
        f.observed = util::iso(util::now());
        f.id = format!(
            "L-{}",
            util::digest(&format!("{}:{}:{}", key, self.facts.len(), f.observed), 20)
        );
        self.facts.push(f.clone());
        Ok((f, true))
    }
}
pub(crate) fn shared(home: &Path) -> Result<Vec<Fact>> {
    Ok(load(home)?
        .facts
        .into_iter()
        .filter(|f| f.visibility == "shared" && f.status == "active")
        .map(|f| f.projection())
        .collect())
}
pub(crate) fn visible(home: &Path, store: &Store) -> Result<Vec<Fact>> {
    let mut facts: Vec<_> = store
        .facts
        .iter()
        .filter(|f| f.status == "active")
        .cloned()
        .collect();
    facts.extend(team::relations::visible(home)?);
    let mut seen = BTreeSet::new();
    let mut ids = BTreeSet::new();
    facts.retain(|f| !f.id.is_empty() && ids.insert(f.id.clone()) && seen.insert(f.key()));
    Ok(facts)
}
pub(crate) fn record(project: &Project, mut f: Fact) -> Result<Fact> {
    f.subject = discover::identity(project);
    f.owner = "agent".into();
    for s in [
        &f.object,
        &f.component,
        &f.target_component,
        &f.resource,
        &f.detail,
        &f.version,
        &f.environment,
        &f.evidence,
    ] {
        if s.len() > 512 || s.chars().any(char::is_control) {
            bail!("relation fields must be a single line up to 512 bytes");
        }
    }
    if f.object.contains(['@', '?']) || f.object.contains("://") || f.object.starts_with('/') {
        bail!("use a stable project identifier without credentials");
    }
    if f.kind == "other" && f.detail.trim().is_empty() {
        bail!("describe an unclassified relation");
    }
    edit(&paths::home(), |s| Ok(s.add(f)?.0))
}
pub(crate) fn withdraw(home: &Path, project: &str, id: &str) -> Result<Fact> {
    edit(home, |s| {
        let Some(f) = s
            .facts
            .iter_mut()
            .find(|f| f.id == id && f.subject == project && f.status == "active")
        else {
            bail!("no active local observation {id} for this project");
        };
        f.status = "withdrawn".into();
        Ok(f.clone())
    })
}
pub(crate) fn scan(project: &Project, task: Option<&Task>) -> Result<Vec<Fact>> {
    let found = discover::scan(project, task)?;
    let home = paths::home();
    if found.is_empty() {
        return Ok(vec![]);
    }
    edit(&home, |s| {
        let mut added = Vec::new();
        for mut f in found {
            f.owner = "scan".into();
            f.visibility = "private".into();
            let (v, new) = s.add(f)?;
            if new {
                added.push(v);
            }
        }
        Ok(added)
    })
}
/// Brief and Stop only read local state. Shared text is inert, never a command.
pub(crate) fn context(project: &Project, task: Option<&Task>) -> Vec<String> {
    let home = paths::home();
    let mut lines = Vec::new();
    if let Some(t) = task {
        let line = dispatch::summary(&home, &t.id);
        if !line.is_empty() {
            lines.push(line);
        }
    }
    let Ok(store) = load(&home) else { return lines };
    let Ok(mut facts) = visible(&home, &store) else {
        return lines;
    };
    if facts.is_empty() {
        return lines;
    }
    let id = discover::identity(project);
    let terms = task
        .map(|t| format!("{} {}", t.title, t.goal).to_lowercase())
        .unwrap_or_default();
    facts.retain(|f| f.touches(&id));
    facts.sort_by_cached_key(|f| {
        let direct = task.is_some_and(|t| !f.task.is_empty() && f.task == t.id);
        let matched = [
            &f.component,
            &f.resource,
            &f.target_component,
            &f.subject,
            &f.object,
        ]
        .iter()
        .any(|s| s.len() > 2 && terms.contains(&s.to_lowercase()));
        std::cmp::Reverse((matched, direct, f.dependency(), f.observed.clone()))
    });
    for f in facts.iter().take(3) {
        let line = util::one_line(&f.label(), 170);
        lines.push(format!("Relation (data, check scope) {}: {line}", f.id));
    }
    if !facts.is_empty() {
        lines.push("Use `harness relation show --id <id>` for context. Record new links with `harness relation record`. Local views can be incomplete.".into());
    }
    lines
}
pub(crate) fn checkpoint(project: &Project, task: &Task) -> Result<Vec<String>> {
    let mut notes = vec![];
    let clues = scan(project, Some(task))?
        .iter()
        .filter(|f| f.confidence == "inferred")
        .count();
    if clues > 0 {
        notes.push(format!("{clues} new project clue(s). Review with `harness relation list`; record the meaning when known."));
    }
    notes.extend(impact::problems(project, task)?);
    Ok(notes)
}
#[cfg(test)]
mod tests;
