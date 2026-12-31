//! Pair an editor pre-image and its successful tool event. A task name,
//! command line, or a mention of a file is never evidence of its authorship.
use crate::{
    paths,
    tasks::{self, Baseline, Task},
    util,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

fn ledger(repo: &Path) -> PathBuf {
    tasks::workspace_state_dir(repo).join("editor-writes.json")
}

pub(crate) fn start(repo: &Path, base: &mut Baseline) {
    if let Ok(book) = util::read_json_or(&ledger(repo), json!({})) {
        base.rest.insert(
            "write_seq".into(),
            json!(book["sequence"].as_u64().unwrap_or(0)),
        );
    }
}

fn executable(path: &Path) -> Option<bool> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 4 * 1024 * 1024 {
        return None;
    }
    Some(meta.permissions().mode() & 0o111 != 0)
}

fn fingerprint(path: &Path) -> Option<String> {
    let mode = executable(path)?;
    let text = fs::read_to_string(path).ok()?;
    Some(util::digest(&format!("{mode}\0{text}"), 64))
}

pub(crate) struct Edit<'a> {
    pub task: &'a Task,
    pub session: &'a str,
    pub cwd: &'a Path,
    pub id: &'a str,
    pub tool: &'a str,
    pub path: &'a str,
    pub input: &'a Value,
}

pub(crate) fn observe(event: Edit<'_>, before: bool) -> Option<()> {
    let Edit {
        task,
        session,
        cwd,
        id,
        tool,
        path,
        input,
    } = event;
    if id.is_empty()
        || path.is_empty()
        || task.session.is_empty()
        || task.session != tasks::normalize_session(session)
        || !matches!(tool, "Write" | "Edit")
    {
        return None;
    }
    let repo = Path::new(&task.root);
    let full = cwd.join(path);
    if full.is_symlink() || !tasks::is_repo_root(repo) {
        return None;
    }
    // A new file cannot be canonicalised yet. Its parent can, including
    // the /var -> /private/var alias on macOS.
    let full = full.parent()?.canonicalize().ok()?.join(full.file_name()?);
    let rel = full.strip_prefix(util::realpath(repo)).ok()?.to_str()?;
    if rel == "AGENTS.md" || rel.starts_with(".harness/") || rel.starts_with(".git/") {
        return None;
    }
    let key = util::digest(rel, 64);
    let call = util::digest(&format!("{session}\0{id}\0{key}"), 64);
    let head = util::git_head(repo);
    if head.is_empty() {
        return None;
    }
    let book = ledger(repo);
    let author = util::digest(&task.session, 32);
    let pending = book.parent()?.join("editing").join(&call);
    if before {
        let dirty = util::git_status(repo)?.into_iter().find(|e| e.path == rel);
        if let Some(dirty) = dirty {
            let previous = util::read_json(&book).ok()??;
            let last = &previous["writes"][&key];
            if !matches!(dirty.code.as_str(), " M" | "??")
                || last["task"] != task.id
                || last["author"] != author
                || last["head"] != head
                || last["content"] != fingerprint(&full)?
            {
                return None;
            }
        }
        let exists = full.try_exists().ok()?;
        let mode = if exists { executable(&full)? } else { false };
        let result = if tool == "Write" {
            input["content"].as_str()?.to_owned()
        } else {
            let old = input["old_string"].as_str()?;
            let new = input["new_string"].as_str()?;
            let text = fs::read_to_string(&full).ok()?;
            if old.is_empty()
                || !text.contains(old)
                || (text.matches(old).count() > 1 && input["replace_all"] != true)
            {
                return None;
            }
            text.replace(old, new)
        };
        let expected = util::digest(&format!("{mode}\0{result}"), 64);
        util::write_json(
            &pending,
            &json!({"head":head,"task":task.id,"expected":expected}),
            util::DEFAULT_MODE,
        )
        .ok()?;
    } else {
        let prior = util::read_json(&pending).ok()??;
        fs::remove_file(&pending).ok()?;
        let content = fingerprint(&full)?;
        if prior["task"] != task.id || prior["head"] != head || prior["expected"] != content {
            return None;
        }
        util::update_json(&book, json!({}), util::DEFAULT_MODE, |value| {
            let seq = value["sequence"].as_u64().unwrap_or(0).saturating_add(1);
            value["sequence"] = json!(seq);
            value["writes"][&key] = json!({
                "task": task.id, "author": author, "head": head,
                "content": content, "sequence": seq
            });
            Ok(())
        })
        .ok()?;
    }
    Some(())
}

#[derive(Default)]
pub(crate) struct Attribution {
    pub concurrent: bool,
    pub foreign: BTreeSet<String>,
    pub own: BTreeSet<String>,
}

pub(crate) fn attributed(
    repo: &Path,
    task: &Task,
    base: &Baseline,
    dirty: &BTreeSet<String>,
) -> Attribution {
    let mut found = Attribution::default();
    if dirty.is_empty() || task.session.is_empty() {
        return found;
    }
    if let Ok(Some(index)) = util::read_json(&paths::tasks_dir().join("index.json")) {
        found.concurrent = index.as_object().into_iter().flatten().any(|(id, entry)| {
            id != &task.id
                && entry["root"] == task.root
                && entry["state"] == "active"
                && tasks::load(id)
                    .is_ok_and(|other| !other.session.is_empty() && other.session != task.session)
        });
    }
    let Some(start) = base.rest.get("write_seq").and_then(Value::as_u64) else {
        return found;
    };
    let Ok(Some(book)) = util::read_json(&ledger(repo)) else {
        return found;
    };
    let Some(entries) = util::git_status(repo) else {
        return found;
    };
    for entry in entries {
        let path = entry.path;
        if !dirty.contains(&path) || path == "AGENTS.md" || path.starts_with(".harness/") {
            continue;
        }
        let row = &book["writes"][util::digest(&path, 64)];
        if row["sequence"].as_u64().unwrap_or(0) <= start || row["head"] != base.head {
            continue;
        }
        let Some(id) = row["task"].as_str() else {
            continue;
        };
        let Ok(writer) = tasks::load(id) else {
            continue;
        };
        if writer.root != task.root
            || writer.session.is_empty()
            || row["author"] != util::digest(&writer.session, 32)
        {
            continue;
        }
        let other = writer.session != task.session && writer.id != task.id;
        found.concurrent |= other;
        if !matches!(entry.code.as_str(), " M" | "??")
            || !fingerprint(&repo.join(&path)).is_some_and(|s| row["content"] == s)
        {
            continue;
        }
        if other {
            found.foreign.insert(path);
        } else if writer.id == task.id {
            found.own.insert(path);
        }
    }
    found
}
