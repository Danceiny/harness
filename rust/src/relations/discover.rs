//! Local discovery. A repository reference is a lead, never permission to visit it.
//! Only a task scan looks beyond manifests and the engineer's task index.
use super::Fact;
use crate::paths::{self, Project};
use crate::tasks::Task;
use crate::util::{self, Result};
use regex::Regex;
use serde_json::Value;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

mod changes;
mod manifest;
#[cfg(test)]
mod tests;
pub(crate) use changes::changed_contracts;

const FILE_LIMIT: usize = 256 * 1024;
const FACT_LIMIT: usize = 512;

fn read(path: &Path, cap: usize) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > cap as u64 {
        return None;
    }
    let mut text = String::new();
    fs::File::open(path)
        .ok()?
        .take(cap as u64 + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() <= cap).then_some(text)
}

/// A path that can be shown without revealing the absolute path or quoting prose.
fn segment(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && s.len() <= 128
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn relative(s: &str) -> bool {
    s.len() <= 240 && s.split('/').all(segment)
}

/// Preserve all namespaces and non-default ports. SSH user names, URL credentials,
/// fragments and query parameters must never appear in a relation or its evidence.
fn remote(raw: &str) -> Option<String> {
    let raw = raw.trim().split(['?', '#']).next()?;
    let raw = raw.strip_prefix("git+").unwrap_or(raw);
    let (scheme, host, path) = if let Some((scheme, rest)) = raw.split_once("://") {
        if !matches!(scheme, "https" | "http" | "ssh" | "git") {
            return None;
        }
        let (host, path) = rest.split_once('/')?;
        (scheme, host.rsplit('@').next()?, path)
    } else {
        let (server, path) = raw.split_once(':')?;
        if server.contains('/') || server.len() < 2 {
            return None;
        }
        ("ssh", server.rsplit('@').next()?, path)
    };
    let host = host.to_ascii_lowercase();
    let (name, port) = host.split_once(':').unwrap_or((&host, ""));
    if !name.split('.').all(segment) || name.contains('_') {
        return None;
    }
    let authority = if port.is_empty()
        || matches!(
            (scheme, port),
            ("https", "443") | ("ssh", "22") | ("http", "80") | ("git", "9418")
        ) {
        name.to_owned()
    } else {
        format!("{name}:{}", port.parse::<u16>().ok()?)
    };
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    if !relative(path) || !path.contains('/') {
        return None;
    }
    let path = if name == "github.com" {
        path.to_ascii_lowercase()
    } else {
        path.to_owned()
    };
    Some(format!("git:{authority}/{path}"))
}

pub(crate) fn identity(project: &Project) -> String {
    let root = util::realpath(&project.root);
    let top = util::git_toplevel(&root).unwrap_or_else(|| root.clone());
    let rel = root.strip_prefix(&top).ok().and_then(Path::to_str);
    let suffix = match rel {
        Some("") => String::new(),
        Some(s) if relative(s) => format!("#{s}"),
        _ => return format!("local:{}", util::digest(&root.to_string_lossy(), 32)),
    };
    let (code, url, _) = util::git_ask_within(
        &top,
        &[
            "config",
            "--local",
            "--no-includes",
            "--get",
            "remote.origin.url",
        ],
        Duration::from_secs(2),
    )
    .text();
    let repo = if code == 0 { remote(&url) } else { None };
    let repo = repo.unwrap_or_else(|| format!("local:{}", paths::place(&top)));
    format!("{repo}{suffix}")
}

fn roots() -> Vec<(PathBuf, String)> {
    crate::projects::entries()
        .unwrap_or_default()
        .into_iter()
        .flat_map(|entry| {
            entry
                .roots
                .into_iter()
                .map(move |path| (paths::expand_user(&path), entry.id.clone()))
        })
        .filter(|(root, _)| root.is_dir())
        .collect()
}

/// One alias may have several origins. Keep all candidates for disambiguation.
pub(crate) fn known() -> Vec<(String, String)> {
    let _reading = util::Reading::begin();
    roots()
        .into_iter()
        .map(|(root, id)| (identity(&Project::new(root)), id))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

struct Scan {
    root: PathBuf,
    // A registry may have hundreds of roots. Only resolve an origin after a
    // path, a declared package or an explicit task link actually points to it.
    projects: BTreeMap<PathBuf, OnceCell<String>>,
    facts: Vec<Fact>,
    task: String,
    head: OnceCell<String>,
}

impl Scan {
    fn new(project: &Project, task: Option<&Task>) -> Self {
        let root = util::realpath(&project.root);
        let mut projects: BTreeMap<_, _> = roots()
            .into_iter()
            .take(128)
            .map(|(dir, _)| (util::realpath(&dir), OnceCell::new()))
            .collect();
        projects.insert(root.clone(), OnceCell::new());
        Self {
            head: OnceCell::new(),
            root,
            projects,
            task: task.map(|t| t.id.clone()).unwrap_or_default(),
            facts: Vec::new(),
        }
    }

    fn lookup(&self, root: &Path) -> Option<String> {
        self.projects
            .get(root)
            .map(|cell| cell.get_or_init(|| identity(&Project::new(root))).clone())
    }

    // A fresh checkout often has no relationships. Resolve its own origin and HEAD
    // only when there is a package or a fact to name, just as for its neighbours.
    fn subject(&self) -> String {
        self.lookup(&self.root).expect("the scan includes its root")
    }

    fn fact(&mut self, mut f: Fact) {
        if self.facts.len() >= FACT_LIMIT || f.object.is_empty() {
            return;
        }
        f.subject = self.subject();
        if f.subject == f.object && f.component == f.target_component {
            return;
        }
        if f.confidence.is_empty() {
            f.confidence = "inferred".into();
        }
        f.task.clone_from(&self.task);
        if f.version.is_empty() {
            f.version
                .clone_from(self.head.get_or_init(|| util::git_head(&self.root)));
        }
        if !self.facts.contains(&f) {
            self.facts.push(f);
        }
    }

    /// Resolve only paths in already known roots. An untrusted dependency path cannot
    /// cause a lookup of the target's git config outside the set of local projects.
    fn target(&self, path: &Path) -> Option<(String, String)> {
        let real = fs::canonicalize(path).ok()?;
        if !self.projects.keys().any(|root| real.starts_with(root)) {
            return None;
        }
        for parent in real.ancestors() {
            if let Some(id) = self.lookup(parent) {
                let component = real.strip_prefix(parent).ok()?.to_str()?;
                if !component.is_empty() && !relative(component) {
                    return None;
                }
                return Some((id, component.to_owned()));
            }
            if parent.join(".git").exists() || parent.join(".harness/project.toml").is_file() {
                break;
            }
        }
        None
    }

    fn links(&mut self, text: &str, source: &str, component: &str) {
        static LINK: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?i)(?:https?://|ssh://|git@)[^\s<>"'()`\[\]]+"#).unwrap()
        });
        for found in LINK.find_iter(text).take(64) {
            let url = found.as_str().trim_end_matches(['.', ',', ';', ':']);
            let url = url.split(['?', '#']).next().unwrap_or_default();
            // A random web URL is not a repository. Only recognize known forge
            // permalink shapes or explicit Git references.
            let stripped = url
                .strip_prefix("https://")
                .or_else(|| url.strip_prefix("http://"));
            let object = if let Some(path) = stripped.and_then(|s| s.strip_prefix("github.com/")) {
                let mut parts = path.split('/');
                let (Some(org), Some(repo)) = (parts.next(), parts.next()) else {
                    continue;
                };
                remote(&format!("https://github.com/{org}/{repo}"))
            } else if let Some((base, _)) = url.split_once("/-/") {
                remote(base)
            } else if url.ends_with(".git") || url.starts_with("git@") || url.starts_with("ssh://")
            {
                remote(url)
            } else {
                None
            };
            if let Some(object) = object {
                if object == self.subject() {
                    continue;
                }
                self.fact(Fact {
                    object,
                    component: component.into(),
                    kind: "related".into(),
                    resource: "repository".into(),
                    detail: "repository reference".into(),
                    evidence: source.into(),
                    ..Fact::default()
                });
            }
        }
    }

    fn history(&mut self, task: Option<&Task>) {
        let path = paths::tasks_dir().join("index.json");
        let Some(index) =
            read(&path, 8 * 1024 * 1024).and_then(|text| serde_json::from_str::<Value>(&text).ok())
        else {
            return;
        };
        let Some(rows) = index.as_object() else {
            return;
        };
        let project_of = |row: &Value| self.lookup(Path::new(row["root"].as_str()?));
        let here = |row: &Value| row["root"].as_str().map(Path::new) == Some(self.root.as_path());
        // "A related to B" and the reciprocal link are the same evidence.
        let pair = |object, a: &str, b: &str| (object, a.min(b).to_owned(), a.max(b).to_owned());
        let mut pairs = BTreeSet::new();
        for (id, row) in rows {
            if !crate::bundle::valid_task_id(id) {
                continue;
            }
            let links = row["related"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .chain(row["parent"].as_str());
            for other in links.take(32) {
                // Initialization handles historical links. Checkpoints concern
                // this task only, including incoming links from other projects.
                if task.is_some_and(|t| t.id != *id && t.id != other) {
                    continue;
                }
                let Some(target) = rows.get(other) else {
                    continue;
                };
                if !crate::bundle::valid_task_id(other) {
                    continue;
                }
                let far = if here(row) {
                    target
                } else if here(target) {
                    row
                } else {
                    continue;
                };
                if let Some(object) = project_of(far) {
                    pairs.insert(pair(object, id, other));
                }
            }
            if pairs.len() >= 64 {
                break;
            }
        }
        if let Some(task) = task {
            for id in task
                .related
                .iter()
                .chain(&task.parent)
                .chain(&task.context_tasks)
                .take(32)
            {
                if let Some(object) = rows.get(id).and_then(project_of) {
                    pairs.insert(pair(object, &task.id, id));
                }
            }
        }
        for (object, a, b) in pairs {
            let key = util::digest(&format!("{a}\0{b}"), 24);
            self.fact(Fact {
                object,
                kind: "history".into(),
                resource: "task".into(),
                evidence: format!("task-link:{key}"),
                detail: "related task".into(),
                version: "unknown".into(),
                ..Fact::default()
            });
        }
    }
}

pub(crate) fn scan(project: &Project, task: Option<&Task>) -> Result<Vec<Fact>> {
    let _reading = util::Reading::begin();
    let mut scan = Scan::new(project, task);
    scan.history(task);
    if let Some(task) = task {
        let key = util::digest(&task.id, 24);
        scan.links(&task.title, &format!("task:{key}"), "");
        scan.links(&task.goal, &format!("task:{key}"), "");
        for output in task.outputs.values().take(32) {
            scan.links(&output.url, &format!("task:{key}"), "");
        }
        if crate::bundle::valid_task_id(&task.id) {
            if let Some(text) = read(&crate::handoff::path_for(task), FILE_LIMIT) {
                // The managed block repeats titles and references already
                // supplied by the task. It is never independent evidence.
                let notes = text
                    .split_once(crate::handoff::META_END)
                    .map_or(text.as_str(), |(_, notes)| notes);
                scan.links(notes, &format!("handoff:{key}"), "");
            }
        }
        changes::links(&mut scan, task);
    }
    manifest::scan(&mut scan);
    Ok(scan.facts)
}
