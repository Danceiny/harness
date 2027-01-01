//! Missing workspaces are hints, never proof that work was accepted.
use crate::{
    bail,
    cli::Args,
    commands::{human, say},
    gc_evidence, gc_runtime, paths,
    tasks::{self, Task},
    util::{self, HarnessError, Result},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, IsTerminal},
    path::{Path, PathBuf},
};

fn missing(t: &Task) -> Option<String> {
    if !t.archived_into.is_empty()
        || !(tasks::OPEN_STATES.contains(&t.state.as_str()) || t.state == "done")
    {
        return None;
    }
    let root = Path::new(&t.root);
    if !root.is_absolute() {
        return Some("invalid or absent project path".into());
    }
    match root.metadata() {
        Ok(m) if m.is_dir() => None,
        Ok(_) => Some("not a directory".into()),
        Err(e) => Some(e.to_string()),
    }
}
fn digest(v: &Value) -> String {
    format!("{:x}", Sha256::digest(v.to_string().as_bytes()))
}
fn safe(id: &str) -> bool {
    id.starts_with("T-") && !id.contains(['/', '\\', '\0'])
}
fn record(id: &str) -> PathBuf {
    tasks::task_dir(id).join(tasks::TASK_FILE)
}
fn archives() -> PathBuf {
    paths::home().join("task-archives")
}
fn archive(key: &str) -> Result<PathBuf> {
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("invalid archive key")
    }
    Ok(archives().join(format!("{key}.json")))
}
fn lookup(id: &str) -> Result<Value> {
    if !safe(id) {
        bail!("expected original task id")
    }
    let t = tasks::load(id)?;
    if t.archived_into.is_empty() {
        bail!("task is not archived")
    }
    let a = util::read_json(&archive(&t.archived_into)?)?
        .ok_or_else(|| HarnessError::new("missing task archive"))?;
    if digest(&a) != t.archived_into || a["sources"][id].is_null() {
        bail!("archive verification failed")
    }
    Ok(a)
}

// Explicit edges form components even if a parent and child cite each other.
fn groups(
    pool: &BTreeMap<String, Task>,
    proposals: Vec<Vec<String>>,
    summaries: Vec<String>,
) -> Vec<(Vec<String>, Vec<String>)> {
    let mut links: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut link = |a: &String, b: &String| {
        if pool.contains_key(a) && pool.contains_key(b) {
            links.entry(a.clone()).or_default().insert(b.clone());
            links.entry(b.clone()).or_default().insert(a.clone());
        }
    };
    for (id, t) in pool {
        for other in t.parent.iter().chain(&t.forks).chain(&t.related) {
            link(id, other)
        }
    }
    let mut notes = BTreeMap::new();
    for (ids, summary) in proposals.into_iter().zip(summaries) {
        if let Some(first) = ids.first() {
            if ids.iter().all(|id| pool.contains_key(id)) {
                for id in &ids {
                    link(first, id)
                }
                notes.insert(first.clone(), summary);
            }
        }
    }
    let mut left: BTreeSet<_> = pool.keys().cloned().collect();
    let mut out = vec![];
    while let Some(first) = left.pop_first() {
        let mut members = vec![first];
        let mut i = 0;
        while i < members.len() {
            for id in links.remove(&members[i]).unwrap_or_default() {
                if left.remove(&id) {
                    members.push(id)
                }
            }
            i += 1;
        }
        members.sort();
        let summaries = members.iter().filter_map(|id| notes.remove(id)).collect();
        out.push((members, summaries));
    }
    out
}

fn compact(raw: &mut Value) {
    // Only collapse repeated events with identical actor, action and payload.
    // Keep the latest timestamp. Unknown fields participate in equality.
    if let Some(entries) = raw.get_mut("history").and_then(Value::as_array_mut) {
        entries.reverse();
        entries.dedup_by(|a, b| {
            let mut x = a.clone();
            let mut y = b.clone();
            if let (Some(x), Some(y)) = (x.as_object_mut(), y.as_object_mut()) {
                x.remove("at");
                y.remove("at");
                x == y
            } else {
                false
            }
        });
        entries.reverse();
    }
}
fn plan(tasks: &[&Task], summaries: &[String]) -> Result<Value> {
    let mut sources = json!({});
    let mut outcomes = BTreeSet::new();
    let mut decisions = BTreeSet::new();
    let mut unresolved = BTreeSet::new();
    for t in tasks {
        let raw = t
            .loaded
            .as_ref()
            .ok_or_else(|| HarnessError::new("missing source version"))?;
        if !t.summary.trim().is_empty() {
            outcomes.insert(t.summary.trim());
        }
        for entry in &t.history {
            if ["decision", "lesson", "waiv", "决策", "经验", "豁免"]
                .iter()
                .any(|term| entry.what.to_lowercase().contains(term))
            {
                decisions.insert(&entry.what);
            }
        }
        for item in &t.dod {
            if item.status == "open" {
                unresolved.insert((&t.id, &item.id, &item.text));
            }
        }
        let mut reduced = raw.clone();
        compact(&mut reduced);
        let removed = |v: &Value| v["history"].as_array().map_or(0, Vec::len);
        sources[&t.id] = json!({"version":digest(raw),"reason":missing(t),"root":t.root,
            "title":t.title,"goal":t.goal,"state":t.state,"outcome":t.summary,"result":t.result,
            "acceptance":t.dod,"blocked":t.blocked,"evidence":gc_evidence::preserve(t)?,
            "duplicate_events":removed(raw)-removed(&reduced)});
    }
    Ok(
        json!({"schema":1,"summaries":summaries,"outcomes":outcomes,"decisions_and_lessons":decisions,"open_items":unresolved,"sources":sources}),
    )
}

fn apply(a: &Value) -> Result<()> {
    apply_checked(a, &BTreeSet::new(), &BTreeMap::new(), false)
}

fn apply_batch(plans: &[Value]) -> Result<()> {
    let pool = tasks::all_tasks()?
        .into_iter()
        .map(|t| (t.id.clone(), t))
        .collect();
    let protected = crate::portfolio::protected(&pool)?;
    let receipts = crate::portfolio::merges();
    for a in plans {
        apply_checked(a, &protected, &receipts, true)?;
    }
    Ok(())
}
fn apply_checked(
    a: &Value,
    protected: &BTreeSet<String>,
    receipts: &crate::portfolio::Receipts,
    batch: bool,
) -> Result<()> {
    if !batch && a["portfolio"] == true {
        return apply_batch(std::slice::from_ref(a));
    }
    let key = digest(a);
    let path = archive(&key)?;
    let sources = a["sources"]
        .as_object()
        .ok_or_else(|| HarnessError::new("missing archive sources"))?;
    let mut ids: Vec<_> = sources.keys().collect();
    ids.sort();
    let mut slots = vec![];
    for id in &ids {
        slots.push(crate::governance::reserve_focus(id)?);
    }
    let mut locks = vec![];
    let mut todo = vec![];
    let full = a["portfolio"] == true;
    for id in ids {
        if !safe(id) {
            bail!("invalid task id")
        }
        let file = record(id);
        locks.push(util::locked(&file, util::LOCK_TIMEOUT)?);
        let t = tasks::load(id)?;
        if &t.id != id {
            bail!("task id changed")
        }
        if t.archived_into == key {
            continue;
        }
        let src = &sources[id];
        let ineligible = if full {
            protected.contains(id)
                || crate::portfolio::reason(&t, receipts).is_none_or(|r| src["disposition"] != r)
        } else {
            missing(&t).is_none()
        };
        if ineligible
            || json!(missing(&t)) != src["reason"]
            || t.root != src["root"]
            || digest(t.loaded.as_ref().unwrap()) != src["version"]
            || gc_evidence::preserve(&t)? != src["evidence"]
        {
            bail!("task {id} changed or recovered; preview again")
        }
        todo.push(t);
    }
    let pending = path.with_extension("pending");
    util::write_json(&path, a, util::DEFAULT_MODE)?;
    let saved =
        util::read_json(&path)?.ok_or_else(|| HarnessError::new("archive readback failed"))?;
    if saved != *a || digest(&saved) != key {
        bail!("archive readback mismatch")
    }
    util::write_json(&pending, &json!(key), util::DEFAULT_MODE)?;
    for t in &todo {
        gc_evidence::prune(t, &saved["sources"][&t.id]["evidence"])?
    }
    for mut t in todo {
        if !full && missing(&t).is_none() {
            bail!("project recovered before archival")
        }
        let mut raw = t.loaded.take().unwrap();
        raw["archived_into"] = json!(key);
        util::write_json(&record(&t.id), &raw, util::DEFAULT_MODE)?;
        t.archived_into = key.clone();
    }
    for id in sources.keys() {
        if lookup(id)? != saved {
            bail!("unverified archive link for {id}")
        }
    }
    for id in sources.keys() {
        let mut raw =
            util::read_json(&record(id))?.ok_or_else(|| HarnessError::new("missing task"))?;
        let t = tasks::load(id)?;
        tasks::index_in(&paths::tasks_dir(), &t);
        tasks::clear_focus_for(&t)?;
        let original = raw.clone();
        compact(&mut raw);
        if raw != original {
            util::write_json(&record(id), &raw, util::DEFAULT_MODE)?
        }
    }
    std::fs::remove_file(pending)?;
    Ok(())
}

// A failed write can leave only part of a group indexed. Reuse the exact
// verified proposal and never regroup its remaining members on retry.
fn interrupted() -> Result<Vec<Value>> {
    let mut pending = vec![];
    if archives().try_exists()? {
        for entry in std::fs::read_dir(archives())? {
            let path = entry?.path();
            if path.extension().and_then(|v| v.to_str()) != Some("pending") {
                continue;
            }
            let a = util::read_json(&path.with_extension("json"))?
                .ok_or_else(|| HarnessError::new("missing pending archive"))?;
            if path != archive(&digest(&a))?.with_extension("pending") {
                bail!("pending archive mismatch")
            }
            pending.push(a);
        }
    }
    Ok(pending)
}

fn confirm(a: &Value, interactive: bool) -> Result<()> {
    say(&util::json_text(a)?);
    if !interactive {
        return Ok(());
    }
    human("Archiving tasks and compacting duplicate events")?;
    say("Archive this group and compact repeated history? [y/N]");
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    if matches!(line.trim(), "y" | "Y" | "yes") {
        apply(a)?;
        say("Archived. Use harness gc --archived <original-id> to inspect this group.");
    }
    Ok(())
}

fn candidates(pool: &BTreeMap<String, Task>) -> Value {
    Value::Array(
        pool.values()
            .map(|t| json!({"id":t.id,"title":t.title,"goal":t.goal,"summary":t.summary}))
            .collect(),
    )
}

/// Return true when this invocation only requested task review.
pub fn review(args: &Args) -> Result<bool> {
    let runtime = args.opt("runtime");
    let id = args.opt("archived");
    let restore_id = args.opt("restore_task");
    let only =
        !restore_id.is_empty() || args.flag("tasks") || !runtime.is_empty() || !id.is_empty();
    if args.flag("auto") || args.flag("release_all") || !args.opt("task").is_empty() {
        if only {
            bail!("task archive options cannot be combined with lease selectors or --auto")
        }
        return Ok(false);
    }
    if !restore_id.is_empty() {
        if !id.is_empty() || !runtime.is_empty() || args.flag("tasks") || args.flag("all") {
            bail!("restore one task at a time")
        }
        let a = lookup(restore_id)?;
        say(&util::json_text(&a["sources"][restore_id])?);
        if !args.flag("dry_run") {
            human("Restore an archived task")?;
            restore(restore_id)?;
            say("Restored original state. Pinned evidence remains retained.");
        }
        return Ok(true);
    }
    if !id.is_empty() {
        say(&util::json_text(&lookup(id)?)?);
        return Ok(true);
    }
    if !matches!(runtime, "" | "auto" | "none" | "claude" | "codex") {
        bail!("expected auto, none, claude or codex")
    }
    let terminal = io::stdin().is_terminal() && io::stdout().is_terminal();
    if !only && !terminal {
        return Ok(false);
    }
    let interactive = terminal && !args.flag("dry_run") && human("Task archive").is_ok();
    let full = args.flag("tasks") && args.flag("all");
    let mut pool = BTreeMap::new();
    for t in tasks::all_tasks()? {
        if (full || missing(&t).is_some()) && safe(&t.id) {
            pool.insert(t.id.clone(), t);
        }
    }
    for a in interrupted()? {
        if let Some(sources) = a["sources"].as_object() {
            for id in sources.keys() {
                pool.remove(id);
            }
        }
        say("Interrupted archive. Resume this exact group?");
        confirm(&a, interactive)?;
    }
    if pool.is_empty() {
        if only {
            say("No tasks with unavailable project directories.")
        }
        return Ok(only);
    }
    if !interactive {
        say(if full {
            "Task archive preview only. Confirm in a human terminal with harness gc --tasks --all."
        } else {
            "Task archive preview only. Confirm in a human terminal with harness gc --tasks."
        })
    }
    if full {
        full_review(&pool, (!runtime.is_empty()).then_some(runtime), interactive)?;
        return Ok(true);
    }
    let candidates = candidates(&pool);
    // A dry run restricts writes, not how we generate the proposal.
    let model = (!runtime.is_empty()).then_some(runtime);
    let (mode, proposals, summaries) = gc_runtime::suggest(model, &candidates);
    say(&format!("Task archive · {mode}"));
    for (ids, notes) in groups(&pool, proposals, summaries) {
        let members: Vec<_> = ids.iter().map(|id| &pool[id]).collect();
        match plan(&members, &notes) {
            Ok(a) => confirm(&a, interactive)?,
            Err(e) => say(&format!("Skipped {ids:?}; no task changes: {e}")),
        }
    }
    Ok(only)
}

// Restore only this record. Other members keep their immutable archive and
// retained evidence. Never infer a new acceptance state or move the focus.
fn restore(id: &str) -> Result<()> {
    if !safe(id) {
        bail!("expected original task id")
    }
    let path = record(id);
    let _slot = crate::governance::reserve_focus(id)?;
    let _lock = util::locked(&path, util::LOCK_TIMEOUT)?;
    let a = lookup(id)?;
    if archive(&digest(&a))?.with_extension("pending").exists() {
        bail!("finish the pending archive first")
    }
    let t = tasks::load(id)?;
    let mut raw = t.loaded.ok_or_else(|| HarnessError::new("missing task"))?;
    raw.as_object_mut()
        .ok_or_else(|| HarnessError::new("invalid task"))?
        .remove("archived_into");
    util::write_json(&path, &raw, util::DEFAULT_MODE)?;
    let restored = tasks::load(id)?;
    tasks::index_in(&paths::tasks_dir(), &restored);
    Ok(())
}

fn full_review(
    pool: &BTreeMap<String, Task>,
    model: Option<&str>,
    interactive: bool,
) -> Result<()> {
    let saved = util::read_json(&crate::portfolio::review_path())?.is_some_and(|v| {
        v["goals"]
            .as_array()
            .is_some_and(|gs| gs.iter().any(|g| g["rules"].is_array()))
    });
    let broad = if saved { Some("none") } else { model };
    let (mode, ids, notes) = crate::portfolio::proposals(pool, broad);
    let (plans, mut report) = portfolio_plan(pool, ids, notes)?;
    let goals = crate::portfolio::organize(pool, &mut report["after_confirmation"], model)?;
    crate::portfolio::watch(pool, &mut report["after_confirmation"])?;
    crate::portfolio::reconcile(pool, &mut report["after_confirmation"])?;
    crate::portfolio::advise(&mut report["after_confirmation"], broad);
    say(&format!("Management goals · {goals}"));
    say(&format!("Full task review · {mode}"));
    say(&util::json_text(&report)?);
    if interactive {
        human("Archive reviewed task groups")?;
        say("Archive all listed candidates, pin evidence and compact repeated events? [y/N]");
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        if matches!(line.trim(), "y" | "Y" | "yes") {
            apply_batch(&plans)?;
            util::write_json(
                &crate::portfolio::review_path(),
                &report["after_confirmation"],
                util::DEFAULT_MODE,
            )?;
            say("Review saved. Use harness gc --archived <original-id> to inspect.");
        }
    }
    Ok(())
}
fn portfolio_plan(
    pool: &BTreeMap<String, Task>,
    ids: Vec<Vec<String>>,
    notes: Vec<String>,
) -> Result<(Vec<Value>, Value)> {
    use crate::portfolio;
    let receipts = portfolio::merges();
    let protected = portfolio::protected(pool)?;
    let mut reasons = BTreeMap::new();
    let mut rejected = BTreeMap::new();
    let mut plans = vec![];
    let mut retained = pool.clone();
    let mut archive = vec![];
    let components = groups(pool, ids, notes);
    for (members, notes) in &components {
        let mut partitions: BTreeMap<_, Vec<&Task>> = BTreeMap::new();
        for id in members {
            let t = &pool[id];
            if protected.contains(id) {
                continue;
            }
            let Some(reason) = portfolio::reason(t, &receipts) else {
                continue;
            };
            if let Err(e) = gc_evidence::preserve(t) {
                rejected.insert(id, e.to_string());
                continue;
            }
            reasons.insert(id.clone(), reason.clone());
            partitions
                .entry((portfolio::project(t), &t.state, &t.branch, reason))
                .or_default()
                .push(t);
        }
        for ts in partitions.values() {
            let mut a = plan(
                ts,
                if ts.len() == members.len() {
                    notes
                } else {
                    &[]
                },
            )?;
            let mut preview = vec![];
            for t in ts {
                a["sources"][&t.id]["disposition"] = json!(reasons[&t.id]);
                retained.remove(&t.id);
                preview.push(
                    json!({"id":t.id,"title":t.title,"state":t.state,"reason":reasons[&t.id]}),
                );
            }
            a["portfolio"] = json!(true);
            archive.push(preview);
            plans.push(a);
        }
    }
    let dashboard = portfolio::dashboard(&retained, &components);
    Ok((
        plans,
        json!({"total":pool.len(),"archive":archive,"skipped":rejected,"after_confirmation":dashboard}),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn fixture(id: &str, state: &str) -> Task {
        let root = paths::home().join("gone");
        let raw = json!({"id":id,"root":root,"state":state,"title":"fix","history":[
            {"what":"retry","by":"one","at":"1"},{"what":"retry","by":"one","at":"2"},
            {"what":"decision","by":"two","at":"3"}],"custom":"preserve"});
        util::write_json(&record(id), &raw, util::DEFAULT_MODE).unwrap();
        tasks::load(id).unwrap()
    }
    #[test]
    fn dry_run_discovers_runtime_without_archiving() {
        use std::os::unix::fs::PermissionsExt;
        let mut home = Home::new("gc-preview-");
        let bin = home.dir.path().to_owned();
        home.set_more("PATH", bin.to_str().unwrap());
        std::env::remove_var("HARNESS_GC_PROPOSAL");
        let marker = bin.join("called");
        let cli = bin.join("claude");
        std::fs::write(
            &cli,
            format!(
                r#"#!/bin/sh
/bin/cat > '{}'
echo '{{"groups":[]}}'
"#,
                marker.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(cli, std::fs::Permissions::from_mode(0o700)).unwrap();
        fixture("T-preview", "done");
        let mut argv = vec!["gc".into(), "--tasks".into(), "--dry-run".into()];
        assert!(review(&crate::cli::parse(&argv).unwrap()).unwrap());
        let prompt = std::fs::read_to_string(&marker).unwrap();
        assert!(prompt.contains("T1") && !prompt.contains("T-preview"));
        assert!(!archives().exists());
        std::fs::remove_file(&marker).unwrap();
        argv.extend(["--runtime".into(), "none".into()]);
        assert!(review(&crate::cli::parse(&argv).unwrap()).unwrap());
        assert!(!marker.exists());
    }

    #[test]
    fn portfolio_keeps_dependencies_and_restores_by_id() {
        let _home = Home::new("portfolio-");
        let mut open = fixture("T-open", "active");
        open.needs.push("T-needed".into());
        let needed = fixture("T-needed", "done");
        let ready = fixture("T-ready", "done");
        std::fs::create_dir_all(&ready.root).unwrap();
        let pool = [open, needed, ready]
            .into_iter()
            .map(|t| (t.id.clone(), t))
            .collect();
        let (plans, view) = portfolio_plan(
            &pool,
            vec![vec!["T-open".into(), "T-ready".into()]],
            vec!["shared".into()],
        )
        .unwrap();
        assert_eq!(plans.len(), 1);
        assert!(plans[0]["sources"]["T-ready"].is_object());
        assert_eq!(view["after_confirmation"]["remaining"], 2);
        assert!(!archives().exists());
        apply(&plans[0]).unwrap();
        assert_eq!(tasks::all_tasks().unwrap().len(), 2);
        restore("T-ready").unwrap();
        assert_eq!(tasks::all_tasks().unwrap().len(), 3);
        assert_eq!(tasks::load("T-ready").unwrap().state, "done");
    }
    #[test]
    fn preview_recheck_and_original_lookup() {
        let _home = Home::new("gc-lookup-");
        let a = fixture("T-a", "paused");
        let b = fixture("T-b", "blocked");
        let proposal = plan(&[&a, &b], &[]).unwrap();
        confirm(&proposal, false).unwrap();
        assert!(!archives().exists());
        std::fs::create_dir_all(&a.root).unwrap();
        assert!(apply(&proposal).is_err());
        std::fs::remove_dir(&a.root).unwrap();
        fixture("T-b", "queued");
        assert!(apply(&proposal).is_err());
        assert!(tasks::load("T-a").unwrap().archived_into.is_empty());
        fixture("T-b", "blocked");
        apply(&proposal).unwrap();
        apply(&proposal).unwrap();
        assert_eq!(lookup("T-a").unwrap(), proposal);
        assert_eq!(lookup("T-b").unwrap()["sources"]["T-a"]["state"], "paused");
        assert!(tasks::all_tasks().unwrap().is_empty());
        let t = tasks::load("T-b").unwrap();
        assert_eq!(t.state, "blocked");
        assert_eq!(t.history.len(), 2);
        assert_eq!(t.loaded.unwrap()["custom"], "preserve");
    }
    #[test]
    fn resume_partial_group_and_detect_corruption() {
        let _home = Home::new("gc-partial-");
        let a = fixture("T-a", "active");
        let b = fixture("T-b", "queued");
        let proposal = plan(&[&a, &b], &[]).unwrap();
        let key = digest(&proposal);
        let path = archive(&key).unwrap();
        util::write_json(&path, &proposal, util::DEFAULT_MODE).unwrap();
        util::write_json(
            &path.with_extension("pending"),
            &json!(key),
            util::DEFAULT_MODE,
        )
        .unwrap();
        let mut raw = a.loaded.unwrap();
        raw["archived_into"] = json!(key);
        util::write_json(&record("T-a"), &raw, util::DEFAULT_MODE).unwrap();
        apply(&interrupted().unwrap()[0]).unwrap();
        assert!(interrupted().unwrap().is_empty());
        assert_eq!(lookup("T-b").unwrap(), proposal);
        util::write_json(&path, &json!({}), util::DEFAULT_MODE).unwrap();
        assert!(lookup("T-a").is_err());
    }
    #[test]
    fn mixed_verdicts_leave_board_without_promoting_open_work() {
        let _home = Home::new("gc-board-");
        let done = fixture("T-done", "done");
        let open = fixture("T-open", "queued");
        assert_eq!(
            crate::snapshot::board_view(true).unwrap()["open"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let a = plan(&[&done, &open], &["shared outcome".into()]).unwrap();
        apply(&a).unwrap();
        assert_eq!(
            crate::snapshot::board_view(true).unwrap()["open"],
            json!([])
        );
        assert_eq!(
            lookup("T-open").unwrap()["sources"]["T-done"]["state"],
            "done"
        );
        assert_eq!(tasks::resolve("T-open").unwrap().state, "queued");
    }
    #[test]
    fn cycles_and_semantic_edges_are_merged_once() {
        let _home = Home::new("gc-cycle-");
        let mut a = fixture("T-a", "active");
        let mut b = fixture("T-b", "blocked");
        a.related.push(b.id.clone());
        b.parent = Some(a.id.clone());
        let pool = [a, b, fixture("T-c", "queued"), fixture("T-d", "paused")]
            .into_iter()
            .map(|t| (t.id.clone(), t))
            .collect();
        let g = groups(
            &pool,
            vec![vec!["T-b".into(), "T-c".into()]],
            vec!["same outcome".into()],
        );
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].0, ["T-a", "T-b", "T-c"]);
        assert_eq!(g[0].1, ["same outcome"]);
    }
    // A paid provider is never contacted by the normal test suite. The live
    // smoke test uses only these synthetic records, never a real task home.
    #[test]
    #[ignore = "explicit live run only: uses the selected CLI's account and quota"]
    fn live_runtime_to_archive() {
        let tool = std::env::var("GC_LIVE_RUNTIME").expect("choose claude or codex");
        assert!(matches!(tool.as_str(), "claude" | "codex"));
        let _home = Home::new("gc-live-");
        for (id, title) in [
            (
                "T-101",
                "Fix duplicate receipts when invoice payment retries",
            ),
            (
                "T-102",
                "Prevent duplicate receipts on invoice payment retry",
            ),
            ("T-103", "Translate weather dashboard to Spanish"),
        ] {
            let mut raw = fixture(id, "queued").loaded.unwrap();
            raw["title"] = json!(title);
            raw["goal"] = json!(title);
            util::write_json(&record(id), &raw, util::DEFAULT_MODE).unwrap();
        }
        let pool = tasks::all_tasks()
            .unwrap()
            .into_iter()
            .filter(|t| missing(t).is_some())
            .map(|t| (t.id.clone(), t))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(pool.len(), 3);
        let (mode, ids, summaries) = gc_runtime::suggest(Some(&tool), &candidates(&pool));
        assert_eq!(
            mode, tool,
            "rule fallback cannot establish live integration"
        );
        let proposed = groups(&pool, ids, summaries);
        assert_eq!(proposed.len(), 2);
        assert_eq!(proposed[0].0, ["T-101", "T-102"]);
        assert!(!proposed[0].1.is_empty());
        let a = plan(&[&pool["T-101"], &pool["T-102"]], &proposed[0].1).unwrap();
        confirm(&a, false).unwrap();
        assert_eq!(tasks::all_tasks().unwrap().len(), 3);
        apply(&a).unwrap();
        for id in ["T-101", "T-102"] {
            assert_eq!(lookup(id).unwrap(), a);
            assert_eq!(tasks::resolve(id).unwrap().state, "queued");
        }
        let board = crate::snapshot::board_view(true).unwrap();
        assert_eq!(board["open"].as_array().unwrap().len(), 1);
        assert_eq!(tasks::all_tasks().unwrap()[0].id, "T-103");
    }
}
