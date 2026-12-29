//! Constrain execution only. Dependency checks and evidence lookups always use original ids.
use super::*;
use std::time::Duration;

fn slot(id: &str) -> PathBuf {
    directory().join("claims").join(util::digest(id, 32))
}
// A delegate can hold the slot without changing the stored task state.
pub(super) fn claimed(id: &str) -> bool {
    let file = slot(id);
    file.with_extension("lock").try_exists().unwrap_or(true)
        && !matches!(util::locked_within(&file, Duration::ZERO), Ok(Some(_)))
}

pub(crate) fn reserve_focus(id: &str) -> Result<Option<util::LockGuard>> {
    enabled()
        .then(|| util::locked(&slot(id), Duration::ZERO))
        .transpose()
}

pub(super) fn occupied(t: &Task) -> Result<bool> {
    Ok(t.state == "active"
        || !t.session.is_empty()
        || crate::lanes::of(&t.id)?.is_some_and(|lane| lane.phase != "ended")
        || util::locked_within(&slot(&t.id), Duration::ZERO)?.is_none())
}

pub(super) fn coordination(op: &Operation) -> String {
    format!(
        "Possible overlap {} ({}). Coordinate now; keep separate until handoff and recheck. {}",
        op.tasks.join(", "),
        op.id,
        util::one_line(&op.reason, 200)
    )
}

fn valid(group: &[Task], inputs: &Inputs) -> Result<()> {
    let first = &group[0];
    let place = paths::place(Path::new(&first.root));
    for t in group {
        if !active(t)
            || t.state == "blocked"
            || t.hold.is_some()
            || t.blocked.is_some()
            || !inputs.approvals(&t.id).is_empty()
            || !crate::asks::open(&t.id)?.is_empty()
        {
            bail!(
                "{} has a hold, outstanding question or incompatible state; use related",
                t.id
            )
        }
        if t.root.is_empty()
            || !Path::new(&t.root).is_dir()
            || paths::place(Path::new(&t.root)) != place
            || sources::project(t) != sources::project(first)
            || t.branch != first.branch
            || t.base != first.base
            || t.parent != first.parent
            || !t.forks.is_empty()
            || t.needs != first.needs
            || t.owner != first.owner
            || t.workspace != first.workspace
            || t.dod.is_empty()
        {
            bail!("different execution boundaries or unclear acceptance; use related")
        }
    }
    let mut pending = first.needs.clone();
    let mut seen = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if group.iter().any(|t| t.id == id) {
            bail!("shared action would depend on itself")
        }
        if seen.insert(id.clone()) {
            pending.extend(members(&[id])?.remove(0).needs);
        }
    }
    Ok(())
}

pub(super) fn check_merge(
    l: &Ledger,
    op: &mut Operation,
    tasks: &[Task],
    inputs: &Inputs,
) -> Result<()> {
    if l.operations.iter().any(|old| {
        old.active
            && matches!(old.kind.as_str(), "merge" | "deferred")
            && old.tasks.iter().any(|id| op.tasks.contains(id))
    }) {
        bail!("a member already has a shared action; inspect it before regrouping")
    }
    for t in tasks {
        if occupied(t)? {
            op.kind = "deferred".into();
            return Ok(());
        }
    }
    valid(tasks, inputs)
}

pub(super) fn reconcile(l: &mut Ledger, limit: usize) -> Result<Vec<String>> {
    let mut changes = vec![];
    for op in l
        .operations
        .iter_mut()
        .filter(|op| op.active && op.kind == "deferred")
        .take(limit)
    {
        let Ok(group) = members(&op.tasks) else {
            op.active = false;
            op.resolved = Some("source unavailable; review again".into());
            changes.push(op.id.clone());
            continue;
        };
        if group
            .iter()
            .map(occupied)
            .collect::<Result<Vec<_>>>()?
            .contains(&true)
        {
            continue;
        }
        let _guards = locks(&op.tasks)?;
        let group = members(&op.tasks)?;
        let inputs = &Inputs::new()?;
        let latest = inputs.inspect(&group)?;
        if latest.boundaries != op.boundaries || valid(&group, inputs).is_err() {
            op.active = false;
            op.resolved = Some("changed; review again".into());
            for (id, v) in latest.versions {
                l.reviewed.remove(&id);
                l.pending.insert(id, v);
            }
        } else {
            if group
                .iter()
                .map(occupied)
                .collect::<Result<Vec<_>>>()?
                .contains(&true)
            {
                continue;
            }
            op.kind = "merge".into();
            op.versions = latest.versions;
            l.reviewed.extend(op.versions.clone());
            for t in group {
                l.pending.remove(&t.id);
            }
            op.revision = fingerprint(&json!([op.id, op.kind, op.versions]));
            op.resolved = Some(util::iso(util::now()));
        }
        changes.push(op.id.clone());
    }
    Ok(changes)
}

pub(super) fn relation<'a>(l: &'a Ledger, id: &str) -> Option<&'a Operation> {
    l.operations
        .iter()
        .find(|op| op.active && op.kind == "merge" && op.tasks.iter().any(|t| t == id))
}

pub(super) fn leader(op: &Operation, all: &[Task], queue: &Queue) -> Result<Option<String>> {
    let mut open = vec![];
    for id in &op.tasks {
        let Some(t) = all.iter().find(|t| &t.id == id) else {
            bail!("{}: missing member {id}; inspect or undo", op.id)
        };
        if active(t) {
            open.push(t)
        }
    }
    Ok(open
        .iter()
        .find(|t| t.state == "active")
        .or_else(|| open.iter().find(|t| queue.can_lead(t, all)))
        .map(|t| t.id.clone()))
}

pub(crate) fn offered(t: &Task, all: &[Task]) -> bool {
    if !enabled() {
        return true;
    }
    let Ok(l) = read() else { return false };
    relation(&l, &t.id).is_none_or(|op| {
        leader(op, all, &Queue::load(util::now())).is_ok_and(|id| id.as_deref() == Some(&t.id))
    })
}

fn check(l: &Ledger, id: &str) -> Result<()> {
    if let Some(op) = relation(l, id) {
        let all = tasks::all_tasks()?;
        let selected = leader(op, &all, &Queue::load(util::now()))?
            .unwrap_or_else(|| "no eligible member".into());
        if selected != id {
            bail!("{id} shares execution {} with {selected}; keep acceptance on the original task or undo the relationship",op.id)
        }
        let t = all.iter().find(|t| t.id == id).unwrap();
        if t.hold.is_some() || t.blocked.is_some() || !tasks::waiting_for(t, &all).is_empty() {
            bail!("shared action {} is waiting", op.id)
        }
    }
    Ok(())
}

pub(crate) fn admit(id: &str) -> Result<()> {
    if enabled() {
        check(&read()?, id)?
    }
    Ok(())
}

// Serialize a transition to active with a review. Always acquire before the task record lock.
pub(crate) fn activating(t: &Task) -> Result<Option<util::LockGuard>> {
    if !enabled()
        || t.state != "active"
        || t.loaded.as_ref().is_some_and(|v| v["state"] == "active")
    {
        return Ok(None);
    }
    let guard = util::locked(&path(), util::LOCK_TIMEOUT)?;
    let l = read()?;
    check(&l, &t.id)?;
    if relation(&l, &t.id).is_some() && tasks::load(&t.id)?.state == "active" {
        bail!("shared action already active")
    }
    Ok(Some(guard))
}

// Hold through worker exit. A singleton also holds its own slot so a later review sees it.
pub(crate) fn claim(id: &str) -> Result<Vec<util::LockGuard>> {
    if !enabled() {
        if let Ok(t) = tasks::load(id) {
            queue::check_worker(&t)?;
        }
        return Ok(vec![]);
    }
    let _guard = util::locked(&path(), util::LOCK_TIMEOUT)?;
    queue::check_worker(&tasks::load(id)?)?;
    let l = read()?;
    check(&l, id)?;
    let mut locks = vec![util::locked(&slot(id), Duration::ZERO)?];
    if let Some(op) = relation(&l, id) {
        locks.push(util::locked(&slot(&op.id), Duration::ZERO)?)
    }
    Ok(locks)
}
