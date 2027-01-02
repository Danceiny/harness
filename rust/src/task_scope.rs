//! Which paths a task answers for. This never supplies the tree id used for
//! verification or publishing. Those checks still read every input.
use crate::{
    own_change,
    paths::{self, Project},
    task_snapshot, task_writes,
    tasks::{self, Baseline, ItemResult, Task},
    util,
};
use serde_json::json;
use std::{collections::BTreeSet, path::Path};

#[derive(Debug, Clone, Default)]
pub(crate) struct Scope {
    pub moved: bool,
    pub excluded: BTreeSet<String>,
    pub paths: BTreeSet<String>,
    pub conflicts: BTreeSet<String>,
    pub owner: &'static str,
    pub reason: &'static str,
    pub head: String,
    pub blocked: bool,
    pub legacy: bool,
}

impl Scope {
    pub fn detached(record: &Baseline) -> Self {
        // Old records can contain directories that were never checkouts (#746).
        let missing = record.rest.contains_key("git_snapshot");
        Self {
            owner: "unknown",
            reason: if missing {
                "repository_missing"
            } else {
                "detached_baseline"
            },
            blocked: missing,
            legacy: !missing,
            ..Self::default()
        }
    }

    pub fn inspect(
        repo: &Path,
        task: &Task,
        base: &Baseline,
        exclude: &str,
        content: &str,
        appeared: bool,
    ) -> Self {
        let head = util::git_head(repo);
        let advanced = head != base.head;
        let mut scope = Self {
            moved: true,
            owner: "task",
            reason: "task_change",
            head,
            ..Self::default()
        };
        if appeared {
            scope.reason = "repository_appeared";
            return scope;
        }
        let Some(mut delta) = task_snapshot::compare(repo, base, exclude) else {
            // Older task records can prove only this narrow exception (#698).
            let changed = match base
                .rest
                .get("initial_untracked_tree")
                .and_then(|v| v.as_str())
            {
                Some(initial) => {
                    content.is_empty()
                        || initial != content
                        || base.place != paths::place(repo)
                        || !tasks::only_untracked(repo)
                }
                None => content != base.tree,
            };
            scope.legacy = true;
            scope.moved = base.begun || changed || advanced;
            scope.owner = "unknown";
            scope.reason = if task.moves.is_empty() {
                "legacy_baseline"
            } else {
                "migrated_baseline"
            };
            return scope;
        };
        if delta.unknown || (!base.head.is_empty() && (content.is_empty() || scope.head.is_empty()))
        {
            scope.owner = "unknown";
            scope.reason = delta.problem.unwrap_or("snapshot_unreadable");
            scope.blocked = true;
            return scope;
        }
        if advanced && !base.head.is_empty() && !delta.inherited.is_empty() {
            if let Some(changed) = util::git_files_between(repo, &base.head, "HEAD") {
                // A commit can touch an inherited path and leave dirty bytes in place.
                for path in changed {
                    if delta.inherited.remove(&path) {
                        delta.overlap.insert(path);
                    }
                }
            } else if !delta.inherited.is_empty() {
                delta.overlap.append(&mut delta.inherited);
            }
        }
        scope.excluded = delta.inherited;
        scope.paths = delta.changed;
        scope.conflicts = delta.overlap;
        // Porcelain v1 also lists untracked nested checkouts and dirty
        // submodules. Their own snapshots carry that work. The parent still
        // answers for a changed gitlink, which appears in its v2 delta.
        if let Some(entries) = task_snapshot::current_status(repo) {
            for entry in entries {
                if !scope.paths.contains(&entry.path)
                    && !scope.excluded.contains(&entry.path)
                    && !scope.conflicts.contains(&entry.path)
                    && tasks::is_repo_root(&repo.join(&entry.path))
                {
                    scope.excluded.insert(entry.path);
                }
            }
        }
        if !scope.conflicts.is_empty() {
            scope.owner = "conflict";
            scope.reason = "ownership_conflict";
            scope.blocked = true;
            return scope;
        }
        if advanced || base.begun {
            if advanced
                && !base.begun
                && scope.paths.is_empty()
                && scope.excluded.is_empty()
                && own_change::only_pulled(task).is_some()
            {
                scope.moved = false;
                scope.owner = "upstream";
                scope.reason = "upstream_fast_forward";
            } else if advanced
                && scope.paths.is_empty()
                && !base.head.is_empty()
                && base.tree == content
            {
                // An empty commit/reset still owes a gate and a delivery decision.
                scope.owner = "unknown";
                scope.reason = "head_changed";
            }
            return scope;
        }
        let other = task_writes::attributed(repo, task, base, &scope.paths);
        if !other.foreign.is_empty() {
            scope.paths.retain(|p| !other.foreign.contains(p));
            scope.excluded.extend(other.foreign.iter().cloned());
        }
        if !scope.paths.is_empty() && other.concurrent && !scope.paths.is_subset(&other.own) {
            scope.owner = "unknown";
            scope.reason = "ownership_unknown";
            scope.blocked = true;
            scope.conflicts = scope.paths.difference(&other.own).cloned().collect();
        } else if scope.paths.is_empty() {
            // A switch back to the starting commit does not undo a previous
            // merge or squash. Retain the task's proven committed pieces.
            if !base.head.is_empty()
                && own_change::raw_pieces(repo, task)
                    .iter()
                    .any(|piece| piece.to.is_some())
            {
                scope.reason = "task_merged";
                return scope;
            }
            scope.moved = false;
            (scope.owner, scope.reason) = if !other.foreign.is_empty() {
                ("other", "other_session")
            } else if !scope.excluded.is_empty() {
                ("inherited", "inherited_unchanged")
            } else {
                ("none", "untouched")
            };
        }
        scope
    }

    pub fn files(&self, repo: &Path, task: &Task) -> Option<Vec<String>> {
        if !self.moved && !self.legacy && !self.blocked {
            return Some(Vec::new());
        }
        let mut files: BTreeSet<_> = own_change::raw_files(repo, task)?.into_iter().collect();
        files.retain(|file| !self.excluded.contains(file));
        files.extend(self.conflicts.iter().cloned());
        Some(files.into_iter().collect())
    }

    pub fn annotate(
        &self,
        item: &mut ItemResult,
        rel: &str,
        reason: &str,
        source: &str,
        paths: &[String],
    ) {
        item.rest.insert("reason".into(), json!(reason));
        item.rest.insert(
            "repository".into(),
            json!(if rel.is_empty() {
                ".".into()
            } else {
                safe_path(rel)
            }),
        );
        item.rest.insert("ownership".into(), json!(self.owner));
        item.rest.insert("delivery_source".into(), json!(source));
        item.rest.insert(
            "paths".into(),
            json!(paths
                .iter()
                .take(20)
                .map(|p| safe_path(p))
                .collect::<Vec<_>>()),
        );
        if !self.head.is_empty() && self.head.bytes().all(|c| c.is_ascii_hexdigit()) {
            item.rest.insert("head".into(), json!(self.head));
        }
        if self.legacy || self.blocked || self.reason == "head_changed" {
            item.rest.insert("scope_reason".into(), json!(self.reason));
        }
        if !self.excluded.is_empty() {
            item.rest
                .insert("excluded_count".into(), json!(self.excluded.len()));
        }
    }

    pub fn problem(&self) -> String {
        let why = match self.reason {
            "ownership_conflict" => "Inherited work changed or disappeared. Check the original and current versions with its owner before closing",
            "ownership_unknown" => "Concurrent edits lack matching task evidence. Identify the writer and isolate this task's changes",
            "repository_missing" => "A repository present at task start is missing. Check its checkout and outstanding work",
            "snapshot_checkout_mismatch" => "The checkout differs from the task baseline. Check the original checkout or task move",
            _ => "Cannot establish ownership from the recorded Git baseline. Check the original task record and Git status",
        };
        let names = self
            .conflicts
            .iter()
            .take(5)
            .map(|p| safe_path(p))
            .collect::<Vec<_>>()
            .join(", ");
        if names.is_empty() {
            why.to_string()
        } else {
            format!("{why}: {names}")
        }
    }
}

pub(crate) fn for_review(repo: &Path, task: &Task) -> Option<Scope> {
    let base = task.baselines.iter().find(|b| {
        b.rest.contains_key("git_snapshot")
            && util::realpath(&Path::new(&task.root).join(&b.path)) == util::realpath(repo)
    })?;
    let config = Project::new(repo);
    let exclude = &config.config().ok()?.state.dir;
    let content = util::git_content_id_unwritten(repo, exclude);
    Some(Scope::inspect(repo, task, base, exclude, &content, false))
}

pub(crate) fn safe_path(path: &str) -> String {
    if Path::new(path).is_absolute()
        || path.split('/').any(|p| p == "..")
        || path.contains(['\n', '\r', '\0'])
        || path.contains("://")
        || path.contains('=')
    {
        return format!("[path-{}]", util::digest(path, 10));
    }
    util::one_line(&crate::summary::redact(path), 160)
}
