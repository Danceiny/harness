//! Engineer-local, read-only scheduling. The queue owns permission to work and shared
//! execution; ranking can neither grant it nor turn a similar title into a merge.
use crate::{
    governance, order, priority,
    tasks::{self, Task},
    util::{self, Moment, Result},
};
use serde_json::{json, Value};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub fn preview() -> Result<Value> {
    preview_with(false)
}

/// The preview with an explicit ranking mode: `rec05` orders ready tasks by REC-05 (promotion
/// after `promote_after`, damage from observed harm, stable order, reason per pair); the default
/// keeps the priority ordering (#776).
pub fn preview_with(rec05: bool) -> Result<Value> {
    let (all, mut gaps) = governance::inventory()?;
    gaps.sort();
    let mut report = rank_with(&all, util::try_now()?, rec05)?;
    report["gaps"] = json!(gaps);
    Ok(report)
}

/// Why a blocked task waits: its reason and need in one line, plus the ask it names.
fn blocked_reason(blocked: &tasks::Blocked) -> String {
    let reason = util::one_line(&blocked.reason, 160);
    let need = util::one_line(&blocked.need, 160);
    let ask = if blocked.ask.is_empty() {
        String::new()
    } else {
        format!(" (ask {})", blocked.ask)
    };
    match (reason.is_empty(), need.is_empty()) {
        (false, false) => format!("blocked: {reason} — needs {need}{ask}"),
        (false, true) => format!("blocked: {reason}{ask}"),
        (true, false) => format!("blocked: needs {need}{ask}"),
        (true, true) => "blocked".into(),
    }
}

/// Who paused a task, when somebody's word put it down; a bare `paused` state has no hold.
fn hold_reason(t: &Task) -> String {
    let field = |name: &str| -> String {
        t.hold
            .as_ref()
            .and_then(|hold| hold.get(name))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let by = field("by");
    let from = field("from");
    let mut reason = if by == "human" || (by.is_empty() && !from.is_empty()) {
        String::from("human hold")
    } else if by.is_empty() {
        String::from("hold")
    } else {
        format!("hold by {by}")
    };
    if !from.is_empty() {
        reason.push_str(&format!(" from {from}"));
    }
    reason
}

#[cfg(test)]
fn rank(all: &[Task], now: Moment) -> Result<Value> {
    rank_with(all, now, false)
}

fn rank_with(all: &[Task], now: Moment, rec05: bool) -> Result<Value> {
    let mut by_id = BTreeMap::new();
    for task in all {
        by_id.entry(task.id.as_str()).or_insert(task);
    }
    let queue = governance::Queue::load(now);
    let approvals = crate::auth::unanswered(None)?;
    let lanes = crate::lanes::all()?;
    let busy = all
        .iter()
        .filter(|t| t.state == "active" && !t.root.is_empty())
        .map(|t| (util::realpath(Path::new(&t.root)), &t.id))
        .collect::<Vec<_>>();
    let mut rows = BTreeMap::new();
    // Only a recorded shared action adds an edge. It matters for ranking but
    // never changes the task's real dependencies or permission to run.
    let heard = crate::inbox::last_heard();
    for (&id, &task) in &by_id {
        if !tasks::OPEN_STATES.contains(&task.state.as_str()) {
            continue;
        }
        let mut row = json!({"id":task.id, "root":task.root, "state":task.state,
            "deadline":task.deadline});
        queue.annotate(task, all, &mut row);
        rows.insert(id, row);
    }
    let legacy = priority::legacy_mode();
    let decisions = priority::contextual(all, now);

    // Follow edges towards the work that could relieve the harm. Traverse once
    // per source, not once per path. Cycles terminate and remain blocked.
    let mut sources = BTreeMap::<&str, BTreeSet<&str>>::new();
    for t in all.iter().filter(|t| {
        rows.contains_key(t.id.as_str())
            && if legacy {
                t.harm == "now"
            } else {
                priority::evaluate(t, now).level == "P0"
            }
    }) {
        let mut pending = vec![t.id.as_str()];
        while let Some(id) = pending.pop() {
            let Some(row) = rows.get(id) else { continue };
            if !sources.entry(id).or_default().insert(&t.id) {
                continue;
            }
            pending.extend(by_id[id].needs.iter().map(String::as_str));
            if let Some(leader) = row["queue_leader"].as_str() {
                if let Some(task) = by_id.get(leader) {
                    pending.push(&task.id);
                }
            }
        }
    }

    let mut ready = vec![];
    let mut waiting = vec![];
    for (id, mut row) in rows {
        let t = by_id[id];
        let decision = &decisions[id];
        row["priority"] = json!(decision.level);
        row["score"] = json!(decision.score);
        row["priority_reason"] = json!(decision.reason);
        row["priority_source"] = json!(decision.source);
        row["priority_review"] = json!(decision.review);
        let mut reasons = vec![];
        let harmed = sources.remove(id).unwrap_or_default();
        row["harm"] = json!(!harmed.is_empty());
        row["harm_sources"] = json!(harmed);
        // Use the latest task update as a conservative bound on uninterrupted
        // queue age. A long-blocked task doesn't inherit the age of its blocker.
        let mut since = util::parse_iso(&t.updated)
            .or_else(|_| util::parse_iso(&t.created))
            .unwrap_or(now)
            .min(now);
        for need in &t.needs {
            match by_id.get(need.as_str()) {
                Some(prior) if prior.state == "done" => {
                    let closed = prior.closed.as_deref().unwrap_or(&prior.updated);
                    since = since.max(util::parse_iso(closed).unwrap_or(now).min(now));
                }
                other => reasons.push(format!(
                    "needs {need} ({})",
                    other.map_or("missing", |p| &p.state)
                )),
            }
        }
        row["needs"] = json!(t.needs);
        // A block or a human hold is the answer to "why not now", whatever the stored state.
        if let Some(blocked) = &t.blocked {
            reasons.push(blocked_reason(blocked));
        } else if t.state == "blocked" {
            reasons.push("blocked".into());
        }
        if t.hold.is_some() {
            reasons.push(hold_reason(t));
        }
        let occupied =
            !t.session.is_empty() || lanes.iter().any(|l| l.task == id && l.phase != "ended");
        row["occupied"] = json!(occupied || t.state == "active");
        if t.state != "queued" {
            if t.state == "paused" {
                if t.hold.is_none() {
                    reasons.push("paused".into());
                }
            } else if t.state != "blocked" {
                reasons.push(t.state.clone());
            }
        } else {
            if decision.level == "P3" && !legacy {
                reasons.push("deferred by priority".into());
            }
            if row["queue_action"] != "execute" {
                reasons.push(format!(
                    "queue: {}",
                    row["queue_action"].as_str().unwrap_or("unknown")
                ));
            }
            if occupied {
                reasons.push("session or lane occupied".into());
            }
            if approvals.iter().any(|a| a["task"] == id) {
                reasons.push("authorization pending".into());
            }
            match crate::asks::open(id) {
                Ok(asks) if asks.is_empty() => {}
                Ok(_) => reasons.push("answer pending".into()),
                Err(_) => reasons.push("unreadable asks".into()),
            }
            let root = Path::new(&t.root);
            if t.root.is_empty() || !root.is_absolute() {
                reasons.push("workspace unavailable: no project root".into());
            } else if !root.is_dir() {
                reasons.push(format!(
                    "workspace unavailable: project root missing ({})",
                    t.root
                ));
            } else {
                let root = util::realpath(root);
                for (occupied, owner) in &busy {
                    if root.starts_with(occupied) || occupied.starts_with(&root) {
                        reasons.push(format!("workspace active: {owner}"));
                    }
                }
            }
        }
        if !reasons.is_empty() {
            row["reasons"] = json!(reasons);
            waiting.push(row);
            continue;
        }

        row["ready_since"] = json!(util::iso(since));
        row["reasons"] = json!([if !harmed.is_empty() {
            "ongoing harm"
        } else {
            "dependencies satisfied"
        }]);
        let key = if legacy {
            // Preserve the former four-hour promotion and dispatch order only
            // on explicit rollback. A legacy deadline never requests a yield.
            let promoted = (now - since).num_seconds() >= 14_400;
            row["promoted"] = json!(promoted);
            if promoted {
                row["reasons"] = json!(["wait threshold reached"]);
                ("0", Reverse(0), Reverse(0), since, 0, None, id)
            } else {
                let deadline = tasks::deadline_of(t)
                    .map(|d| d.timestamp())
                    .unwrap_or(i64::MAX);
                (
                    "1",
                    Reverse(0),
                    Reverse(harmed.len()),
                    since,
                    deadline,
                    None,
                    id,
                )
            }
        } else {
            // The board and history count the same uninterrupted ready time.
            let score = decision.score;
            row["wait_bonus"] = json!(decision.points.waiting);
            (
                decision.level,
                Reverse(score),
                Reverse(0),
                now,
                0,
                Some(order::ties(t, now, &heard)),
                id,
            )
        };
        ready.push((key, row));
    }
    ready.sort_by(|(left, _), (right, _)| left.cmp(right));
    let stated = if legacy {
        Vec::new()
    } else {
        order::stated_ids()
    };
    if !legacy {
        order::apply_stated(&mut ready, |((level, _, _, _, _, _, id), _)| {
            if *level == "P0" {
                return None;
            }
            stated.iter().position(|named| named == *id)
        });
    }
    let mut ready: Vec<Value> = ready.into_iter().map(|(_, r)| r).collect();
    let mut waiting: Vec<Value> = waiting;
    if rec05 {
        apply_rec05(&mut ready, &mut waiting, &by_id, now);
    } else {
        // A3 (#708): every ready row says why it stands where it does, in the priority order.
        for row in ready.iter_mut() {
            let Some(id) = row["id"].as_str().map(str::to_string) else {
                continue;
            };
            let (Some(task), Some(decision)) = (by_id.get(id.as_str()), decisions.get(&id)) else {
                continue;
            };
            let basis = priority_basis(row, task, decision, &heard, &stated, legacy);
            row["ordering_basis"] = json!(basis);
        }
    }
    // A3 (#708): every row carries its `needs` chain to its roots; a cycle is named where it
    // closes and that branch stops, so a cycle can neither hang nor expand forever.
    annotate_chains(&mut ready, &mut waiting, &by_id);
    let mut report = json!({"ready":ready, "waiting":waiting});
    // A3 (#708): which ordering produced the list, so a reader can cite the right rules.
    report["ranking"] = json!(if rec05 { "rec05" } else { "priority" });
    if legacy {
        report["promote_after_seconds"] = json!(14_400);
    }
    Ok(report)
}

/// A3 (#708): the priority ordering's reasons for one ready row, in the order the comparator
/// uses them: priority level and why, score and its parts (descending), the wait bonus, harm
/// sources and satisfied dependencies, then the shared tie-breaks and any human stated order.
fn priority_basis(
    row: &Value,
    task: &Task,
    decision: &priority::Decision,
    heard: &std::collections::HashMap<String, String>,
    stated: &[String],
    legacy: bool,
) -> Vec<String> {
    let id = row["id"].as_str().unwrap_or("");
    let sources: Vec<&str> = row["harm_sources"]
        .as_array()
        .map(|list| list.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut basis = Vec::new();
    if legacy {
        if row["promoted"] == true {
            basis.push("legacy order: wait threshold reached (ready ≥ 4h)".into());
        } else {
            basis.push("legacy order: harm sources, then ready since, then deadline".into());
        }
        basis.push(format!(
            "harm sources: {}",
            if sources.is_empty() {
                "none".to_string()
            } else {
                sources.join(", ")
            }
        ));
    } else {
        basis.push(format!(
            "priority {} ({}): {}",
            row["priority"].as_str().unwrap_or(""),
            row["priority_source"].as_str().unwrap_or(""),
            row["priority_reason"].as_str().unwrap_or("")
        ));
        let p = &decision.points;
        basis.push(format!(
            "score {} = impact {} + delay {} + dependencies {} + intent {} + waiting {}",
            decision.score, p.impact, p.delay, p.dependencies, p.intent, p.waiting
        ));
        basis.push(format!(
            "wait bonus {} (ready since {})",
            row["wait_bonus"].as_u64().unwrap_or(0),
            row["ready_since"].as_str().unwrap_or("")
        ));
        if sources.is_empty() {
            basis.push("dependencies satisfied".into());
        } else {
            basis.push(format!("ongoing harm from {}", sources.join(", ")));
        }
        if task.needs.is_empty() {
            basis.push("no dependencies".into());
        } else {
            basis.push(format!("dependencies done: {}", task.needs.join(", ")));
        }
    }
    let deadline = row["deadline"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| "none".into());
    let heard_at = heard.get(id).cloned().unwrap_or_default();
    basis.push(format!(
        "tie-break: deadline {deadline} (earliest), human message {} (latest), created {}, id {id}",
        if heard_at.is_empty() {
            "none".into()
        } else {
            heard_at
        },
        task.created
    ));
    if !legacy && row["priority"] != "P0" {
        if let Some(at) = stated.iter().position(|named| named == id) {
            basis.push(format!(
                "human stated order: position {} of {}",
                at + 1,
                stated.len()
            ));
        }
    }
    basis
}

/// A3 (#708): `dependency_chain` on every ready and waiting row, following `needs` towards the
/// roots; a missing task is named `missing`, a done task stops the chain, and a cycle is written
/// `(…, cycle)` and stops that branch. `cycle` holds the closed loop when one was met.
fn annotate_chains(ready: &mut [Value], waiting: &mut [Value], by_id: &BTreeMap<&str, &Task>) {
    for row in ready.iter_mut().chain(waiting.iter_mut()) {
        let Some(id) = row["id"].as_str().map(str::to_string) else {
            continue;
        };
        let (lines, cycle) = dependency_chain(&id, by_id);
        row["dependency_chain"] = json!(lines);
        if row.get("cycle").is_none() {
            if let Some(cycle) = cycle {
                row["cycle"] = json!(cycle);
            }
        }
    }
}

fn dependency_chain(id: &str, by_id: &BTreeMap<&str, &Task>) -> (Vec<String>, Option<Vec<String>>) {
    fn visit(
        from: &str,
        by_id: &BTreeMap<&str, &Task>,
        stack: &mut Vec<String>,
        expanded: &mut BTreeSet<String>,
        lines: &mut Vec<String>,
        cycle: &mut Option<Vec<String>>,
    ) {
        if !expanded.insert(from.to_string()) {
            return;
        }
        let Some(task) = by_id.get(from) else {
            return;
        };
        let mut needs: Vec<&str> = task.needs.iter().map(String::as_str).collect();
        needs.sort_unstable();
        needs.dedup();
        if needs.is_empty() {
            lines.push(format!("{from} has no dependencies"));
            return;
        }
        for need in needs {
            let state = by_id
                .get(need)
                .map_or("missing".to_string(), |task| task.state.clone());
            if let Some(at) = stack.iter().position(|seen| seen == need) {
                let mut path: Vec<String> = stack[at..].to_vec();
                path.push(need.to_string());
                if cycle.is_none() {
                    *cycle = Some(path);
                }
                let line = format!("{from} needs {need} ({state}, cycle)");
                if !lines.contains(&line) {
                    lines.push(line);
                }
                continue;
            }
            lines.push(format!("{from} needs {need} ({state})"));
            if state == "done" {
                continue;
            }
            stack.push(need.to_string());
            visit(need, by_id, stack, expanded, lines, cycle);
            stack.pop();
        }
    }
    let mut lines = Vec::new();
    let mut cycle = None;
    let mut stack = vec![id.to_string()];
    let mut expanded = BTreeSet::new();
    visit(id, by_id, &mut stack, &mut expanded, &mut lines, &mut cycle);
    (lines, cycle)
}

/// Order ready tasks by REC-05: ready tasks are units of the seeded engine, unmet `needs` are
/// their prerequisites, harm under way observed on a task is its damage, a task that shares a
/// recorded execution (a merge) is one unit with its leader, and promotion after
/// `promote_after` seconds of uninterrupted readiness outranks every later arrival. The order,
/// damage, cycle and pair reasons are added to the rows, so A3 can print them.
fn apply_rec05(
    ready: &mut Vec<Value>,
    waiting: &mut [Value],
    by_id: &BTreeMap<&str, &Task>,
    now: Moment,
) {
    use crate::schedule_rank::{Engine, Policy, SeedHarm, SeedState, SeedUnit};
    let policy = Policy::default();
    let mut leader_of: BTreeMap<&str, &str> = BTreeMap::new();
    let mut members: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for row in ready.iter().chain(waiting.iter()) {
        let Some(id) = row["id"].as_str() else {
            continue;
        };
        let leader = row["queue_leader"]
            .as_str()
            .filter(|leader| !leader.is_empty())
            .unwrap_or(id);
        leader_of.insert(id, leader);
    }
    for (&id, &leader) in &leader_of {
        members.entry(leader).or_default().push(id);
    }
    for list in members.values_mut() {
        list.sort_unstable();
    }
    let key_of =
        |task: &str| -> String { leader_of.get(task).copied().unwrap_or(task).to_string() };
    let mut satisfied: Vec<String> = Vec::new();
    let mut units: Vec<SeedUnit> = Vec::new();
    let mut seen_units: BTreeSet<String> = BTreeSet::new();
    let mut push_unit =
        |key: String, tasks: Vec<String>, requires: Vec<String>, state: SeedState| {
            if seen_units.insert(key.clone()) {
                units.push(SeedUnit {
                    key,
                    tasks,
                    requires,
                    state,
                });
            }
        };
    for row in ready.iter() {
        let Some(id) = row["id"].as_str() else {
            continue;
        };
        let key = key_of(id);
        if key != id {
            continue; // a shared task follows its leader's unit
        }
        let since = row["ready_since"]
            .as_str()
            .and_then(|text| util::parse_iso(text).ok())
            .unwrap_or(now)
            .min(now);
        let tasks = members
            .get(id)
            .cloned()
            .unwrap_or_else(|| vec![id])
            .iter()
            .map(|s| s.to_string())
            .collect();
        let requires = requires_of(id, by_id, &key_of, &mut satisfied);
        push_unit(key, tasks, requires, SeedState::Ready(since));
    }
    // A waiting task whose only barrier is an unmet dependency is a blocked unit; anything else
    // (paused, held, blocked by a fact, occupied workspace, pending approval) is not dispatched
    // by REC-05 either and stays in `waiting`.
    for row in waiting.iter() {
        let Some(id) = row["id"].as_str() else {
            continue;
        };
        if row["state"] != "queued" {
            continue;
        }
        if row["queue_leader"]
            .as_str()
            .is_some_and(|leader| leader != id)
        {
            continue;
        }
        let reasons = row["reasons"].as_array().cloned().unwrap_or_default();
        let dependency_only = !reasons.is_empty()
            && reasons.iter().all(|reason| {
                reason.as_str().is_some_and(|text| {
                    text.starts_with("needs ")
                        || text == "queue: blocked"
                        || text == "deferred by priority"
                })
            });
        if !dependency_only {
            continue;
        }
        let key = key_of(id);
        if key != id {
            continue;
        }
        let tasks = members
            .get(id)
            .cloned()
            .unwrap_or_else(|| vec![id])
            .iter()
            .map(|s| s.to_string())
            .collect();
        let requires = requires_of(id, by_id, &key_of, &mut satisfied);
        if requires.is_empty() {
            continue;
        }
        let since = util::parse_iso(&by_id[id].updated)
            .or_else(|_| util::parse_iso(&by_id[id].created))
            .unwrap_or(now)
            .min(now);
        push_unit(key, tasks, requires, SeedState::Blocked(since));
    }
    let mut harm: Vec<SeedHarm> = Vec::new();
    for task in by_id.values() {
        let ladder = tasks::ladder_of(task);
        if tasks::harm_under_way(task, &ladder) {
            let at = util::parse_iso(&task.updated)
                .or_else(|_| util::parse_iso(&task.created))
                .unwrap_or(now)
                .min(now);
            let evidence = if task.why_urgent.is_empty() {
                Some(task.severity_evidence.clone()).filter(|text| !text.is_empty())
            } else {
                Some(task.why_urgent.clone())
            };
            harm.push(SeedHarm {
                task: task.id.clone(),
                severity: 5,
                at,
                evidence,
            });
        }
    }
    let engine = Engine::seeded(policy.clone(), units, &satisfied, harm, now);
    let order = engine.rec05_order(Some(now));

    let mut by_key: BTreeMap<String, Value> = BTreeMap::new();
    for row in ready.drain(..) {
        if let Some(id) = row["id"].as_str() {
            by_key.insert(id.to_string(), row);
        }
    }
    let damage = &order.damage;
    let promote = crate::schedule_rank::span(policy.promote_after);
    let mut ranked: Vec<Value> = Vec::new();
    for (rank, key) in order.ready.iter().enumerate() {
        let Some(mut row) = by_key.remove(key) else {
            continue;
        };
        let lane = order.lane.get(key).copied().unwrap_or("damage");
        let ready_since = row["ready_since"].as_str().unwrap_or_default().to_string();
        let waiting_seconds = util::parse_iso(&ready_since)
            .map(|since| (now - since).num_seconds().max(0))
            .unwrap_or(0);
        let mut reasons: Vec<String> = row["reasons"]
            .as_array()
            .map(|list| {
                list.iter()
                    .map(|r| r.as_str().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default();
        // #708: one machine-readable basis list, the same reasons a person reads.
        let mut basis: Vec<String> = vec![format!(
            "排序依据：{}",
            if lane == "promoted" {
                format!("已提升（等待 ≥ {promote}），提升后按就绪先后")
            } else {
                "实际损害从大到小，同损害按就绪先后".into()
            }
        )];
        if let Some(d) = damage.get(key) {
            let sources: Vec<&str> = d["sources"]
                .as_array()
                .map(|list| list.iter().filter_map(|s| s["task"].as_str()).collect())
                .unwrap_or_default();
            basis.push(format!(
                "实际损害 {} = 直接 {} + 继承 {}（来源：{}）",
                d["total"].as_i64().unwrap_or(0),
                d["direct"].as_i64().unwrap_or(0),
                d["inherited"].as_i64().unwrap_or(0),
                if sources.is_empty() {
                    "无".to_string()
                } else {
                    sources.join(", ")
                }
            ));
        }
        if let Some((ahead, behind)) = order.neighbours.get(key) {
            if let Some(ahead) = ahead.as_ref().filter(|a| !a.is_null()) {
                basis.push(format!(
                    "排在 {} 之后：{}",
                    ahead["key"].as_str().unwrap_or(""),
                    neighbour_text(
                        &ahead["because"],
                        damage.get(key),
                        damage.get(ahead["key"].as_str().unwrap_or("")),
                        false,
                        &promote
                    )
                ));
            }
            if let Some(behind) = behind.as_ref().filter(|b| !b.is_null()) {
                basis.push(format!(
                    "排在 {} 之前：{}",
                    behind["key"].as_str().unwrap_or(""),
                    neighbour_text(
                        &behind["because"],
                        damage.get(key),
                        damage.get(behind["key"].as_str().unwrap_or("")),
                        true,
                        &promote
                    )
                ));
            }
        }
        reasons.extend(basis.iter().cloned());
        row["ordering_basis"] = json!(basis);
        row["rank"] = json!(rank + 1);
        row["lane"] = json!(lane);
        row["promoted"] = json!(lane == "promoted");
        row["rec05_damage"] = damage.get(key).cloned().unwrap_or(Value::Null);
        row["waiting"] = json!(waiting_seconds);
        let (ahead, behind) = order.neighbours.get(key).cloned().unwrap_or((None, None));
        row["ahead"] = ahead.unwrap_or(Value::Null);
        row["behind"] = behind.unwrap_or(Value::Null);
        row["reasons"] = json!(reasons);
        ranked.push(row);
    }
    // Any ready row the engine did not place (a task that is somehow not in `by_id`) keeps a
    // place after the ranked ones rather than vanishing.
    for (_, row) in by_key {
        ranked.push(row);
    }
    *ready = ranked;

    for row in waiting.iter_mut() {
        let Some(id) = row["id"].as_str().map(str::to_string) else {
            continue;
        };
        if let Some(damage) = damage.get(&id) {
            row["rec05_damage"] = damage.clone();
        }
        if let Some(cycle) = order.cycles.get(&id) {
            if let Some(path) = cycle {
                row["cycle"] = json!(path);
            }
        }
        if let Some(unmet) = order.waiting_for.get(&id) {
            row["waiting_for"] = json!(unmet);
            if let Some(cycle) = order.cycles.get(&id).and_then(Option::as_ref) {
                let mut reasons: Vec<String> = row["reasons"]
                    .as_array()
                    .map(|list| {
                        list.iter()
                            .map(|r| r.as_str().unwrap_or("").to_string())
                            .collect()
                    })
                    .unwrap_or_default();
                reasons.push(format!(
                    "死锁：{} 互相等待，环上的单元谁都不会就绪",
                    cycle.join(" → ")
                ));
                row["reasons"] = json!(reasons);
            }
        }
    }
}

/// The prerequisites of the unit led by `id`: the leader's own unmet `needs` plus every member's,
/// mapped to the unit keys that satisfy them. A need that is done is satisfied and dropped.
fn requires_of(
    id: &str,
    by_id: &BTreeMap<&str, &Task>,
    key_of: &dyn Fn(&str) -> String,
    satisfied: &mut Vec<String>,
) -> Vec<String> {
    let mut needs: Vec<String> = Vec::new();
    // The leader's own needs and every member's that shares this leader's unit.
    for (&task_id, &task) in by_id.iter() {
        if task_id == id || key_of(task_id) == id {
            needs.extend(task.needs.iter().cloned());
        }
    }
    needs.sort();
    needs.dedup();
    let mut requires: Vec<String> = Vec::new();
    for need in needs {
        match by_id.get(need.as_str()) {
            Some(other) if other.state == "done" => satisfied.push(key_of(&need)),
            _ => requires.push(key_of(&need)),
        }
    }
    requires.sort();
    requires.dedup();
    requires
}

fn neighbour_text(
    because: &Value,
    ours: Option<&Value>,
    theirs: Option<&Value>,
    speaking_as_ahead: bool,
    promote: &str,
) -> String {
    let total = |value: Option<&Value>| value.map_or(0, |d| d["total"].as_i64().unwrap_or(0));
    match because.as_str() {
        Some("a-promoted") => {
            if speaking_as_ahead {
                format!("我已提升（等待 ≥ {promote}），对方还没有")
            } else {
                format!("对方已提升（等待 ≥ {promote}），我还没有")
            }
        }
        Some("more-damage") => {
            let (a, b) = (total(ours), total(theirs));
            if speaking_as_ahead {
                format!("我的实际损害更大（{a} > {b}）")
            } else {
                format!("对方的实际损害更大（{a} > {b}）")
            }
        }
        Some("older") => {
            if speaking_as_ahead {
                "同一档，我就绪更早".into()
            } else {
                "同一档，对方就绪更早".into()
            }
        }
        _ => "完全相同，按键名".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn task(home: &Home, id: &str, needs: &[&str]) -> Task {
        let root = home.dir.path().join(id);
        std::fs::create_dir_all(&root).unwrap();
        Task {
            id: id.into(),
            root: root.display().to_string(),
            created: "2026-01-01T04:00:00Z".into(),
            title: "same title".into(),
            needs: needs.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    fn save(task: &Task) {
        let dir = tasks::task_dir(&task.id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(tasks::TASK_FILE),
            serde_json::to_vec(task).unwrap(),
        )
        .unwrap();
    }

    /// A task whose working root is a real directory of its project `name` under the scratch
    /// directory; several names are several projects of the same engineer.
    fn in_project(home: &Home, name: &str, id: &str) -> Task {
        let root = home.dir.path().join(format!("project-{name}"));
        std::fs::create_dir_all(&root).unwrap();
        let mut t = task(home, id, &[]);
        t.root = root.display().to_string();
        t
    }

    fn row<'a>(result: &'a Value, list: &str, id: &str) -> &'a Value {
        result[list]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap_or_else(|| panic!("{id} is not in {list}: {}", result[list]))
    }

    fn reasons(result: &Value, list: &str, id: &str) -> Vec<String> {
        row(result, list, id)["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn tasks_across_projects_dedupe_by_id_and_state_every_reason_to_wait() {
        let mut home = Home::new("global-list-");
        home.set_more("HARNESS_NOW", "2026-01-01T04:00:00Z");
        let mut blocked = in_project(&home, "alpha", "T-blocked");
        blocked.state = "blocked".into();
        blocked.blocked = Some(tasks::Blocked {
            reason: "vendor console wants a login".into(),
            need: "the vendor login".into(),
            ask: "A-1".into(),
            ..Default::default()
        });
        let mut held = in_project(&home, "alpha", "T-held");
        held.state = "paused".into();
        held.hold = Some(serde_json::from_value(json!({"by": "human", "from": "M-7"})).unwrap());
        let mut plain_paused = in_project(&home, "beta", "T-paused");
        plain_paused.state = "paused".into();
        let mut missing_root = in_project(&home, "beta", "T-gone");
        missing_root.root = home
            .dir
            .path()
            .join("deleted-project")
            .display()
            .to_string();
        let mut empty_root = in_project(&home, "beta", "T-noroot");
        empty_root.root = String::new();
        let mut dependent = in_project(&home, "beta", "T-dep");
        dependent.needs = vec!["T-ready-a".into()];
        for t in [
            in_project(&home, "alpha", "T-ready-a"),
            in_project(&home, "beta", "T-ready-b"),
            blocked,
            held,
            plain_paused,
            missing_root,
            empty_root,
            dependent,
        ] {
            save(&t);
        }
        let result = preview().unwrap();
        let ready: Vec<&str> = result["ready"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert_eq!(ready, vec!["T-ready-a", "T-ready-b"], "{ready:?}");
        // A paused task is never runnable, whichever way it was put down.
        for id in ["T-held", "T-paused", "T-blocked", "T-dep"] {
            assert!(!ready.contains(&id), "{id} must not be listed as ready");
        }
        assert_eq!(
            reasons(&result, "waiting", "T-held"),
            vec!["human hold from M-7"]
        );
        assert_eq!(reasons(&result, "waiting", "T-paused"), vec!["paused"]);
        let blocked_reasons = reasons(&result, "waiting", "T-blocked");
        assert_eq!(blocked_reasons.len(), 1, "{blocked_reasons:?}");
        assert!(blocked_reasons[0].contains("blocked: vendor console wants a login"));
        assert!(blocked_reasons[0].contains("needs the vendor login"));
        assert!(blocked_reasons[0].contains("ask A-1"));
        assert_eq!(
            reasons(&result, "waiting", "T-dep"),
            vec![
                "needs T-ready-a (queued)".to_string(),
                "queue: blocked".to_string()
            ]
        );
        let gone = reasons(&result, "waiting", "T-gone");
        assert!(
            gone.iter()
                .any(|r| r.starts_with("workspace unavailable: project root missing")),
            "{gone:?}"
        );
        assert_eq!(
            reasons(&result, "waiting", "T-noroot"),
            vec!["workspace unavailable: no project root".to_string()]
        );
        assert!(result["gaps"].as_array().unwrap().is_empty());

        // The same id twice in one scan is one row: the row keeps the first and the list keeps
        // its order.
        let all = governance::inventory().unwrap().0;
        let mut doubled = all.clone();
        doubled.extend(all.iter().cloned());
        let ranked = rank(&doubled, util::parse_iso("2026-01-01T04:00:00Z").unwrap()).unwrap();
        assert_eq!(ranked["ready"].as_array().unwrap().len(), 2);
        assert_eq!(ranked["waiting"].as_array().unwrap().len(), 6);
    }

    #[test]
    fn another_engineers_home_is_never_read_and_corrupt_records_are_named_errors() {
        let mut home = Home::new("global-identity-");
        home.set_more("HARNESS_NOW", "2026-01-01T04:00:00Z");
        std::fs::create_dir_all(home.engineer()).unwrap();
        std::fs::write(
            home.engineer().join("engineer.toml"),
            "[engineer]\nid = \"default\"\n",
        )
        .unwrap();
        // Two engineers on this machine: the roster names the default, as a real machine does.
        std::fs::write(
            home.machine().join("machine.toml"),
            "default = \"default\"\n",
        )
        .unwrap();
        save(&in_project(&home, "mine", "T-mine"));
        // A second engineer on the same machine, with tasks of their own.
        let other = home.machine().join("engineers").join("other");
        std::fs::create_dir_all(other.join("tasks").join("T-theirs")).unwrap();
        std::fs::write(other.join("engineer.toml"), "[engineer]\nid = \"other\"\n").unwrap();
        let mut theirs = Task {
            id: "T-theirs".into(),
            root: other.join("project").display().to_string(),
            created: "2026-01-01T04:00:00Z".into(),
            title: "theirs".into(),
            ..Default::default()
        };
        std::fs::create_dir_all(&theirs.root).unwrap();
        theirs.state = "queued".into();
        std::fs::write(
            other.join("tasks/T-theirs/task.json"),
            serde_json::to_vec(&theirs).unwrap(),
        )
        .unwrap();
        // Records that cannot be read or trusted, each named on its own line.
        let broken = tasks::task_dir("T-bad-json");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join(tasks::TASK_FILE), "{").unwrap();
        let missing = tasks::task_dir("T-missing");
        std::fs::create_dir_all(&missing).unwrap();
        let mismatch = tasks::task_dir("T-mismatch");
        std::fs::create_dir_all(&mismatch).unwrap();
        let mut wrong = in_project(&home, "mine", "T-elsewhere");
        wrong.id = "T-other-id".into();
        std::fs::write(
            mismatch.join(tasks::TASK_FILE),
            serde_json::to_vec(&wrong).unwrap(),
        )
        .unwrap();
        let unknown = tasks::task_dir("T-unknown-state");
        std::fs::create_dir_all(&unknown).unwrap();
        let mut odd = in_project(&home, "mine", "T-odd");
        odd.id = "T-unknown-state".into();
        odd.state = "someday".into();
        std::fs::write(
            unknown.join(tasks::TASK_FILE),
            serde_json::to_vec(&odd).unwrap(),
        )
        .unwrap();
        let linked = tasks::task_dir("T-linked");
        std::fs::create_dir_all(&linked).unwrap();
        std::os::unix::fs::symlink(broken.join(tasks::TASK_FILE), linked.join(tasks::TASK_FILE))
            .unwrap();
        std::fs::write(tasks::task_dir("T-not-a-dir"), "x").unwrap();

        let result = preview().unwrap();
        let ids: Vec<&str> = result["ready"]
            .as_array()
            .unwrap()
            .iter()
            .chain(result["waiting"].as_array().unwrap())
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["T-mine"], "{ids:?}");
        assert!(!result.to_string().contains("T-theirs"), "{result}");
        let gaps: Vec<&str> = result["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g.as_str().unwrap())
            .collect();
        assert_eq!(gaps.len(), 6, "{gaps:?}");
        assert!(
            gaps.iter()
                .any(|g| g.starts_with("T-bad-json: unreadable task record:")),
            "{gaps:?}"
        );
        assert!(
            gaps.iter().any(|g| g == &"T-missing: missing task record"),
            "{gaps:?}"
        );
        assert!(
            gaps.iter()
                .any(|g| g == &"T-mismatch: task record id does not match its directory"),
            "{gaps:?}"
        );
        assert!(
            gaps.iter()
                .any(|g| g == &"T-unknown-state: unknown task state: someday"),
            "{gaps:?}"
        );
        assert!(
            gaps.iter().any(|g| g == &"T-linked: invalid directory"),
            "{gaps:?}"
        );
        assert!(
            gaps.iter().any(|g| g == &"T-not-a-dir: invalid directory"),
            "{gaps:?}"
        );
        // The machine home is never named in a gap line.
        assert!(
            gaps.iter()
                .all(|g| !g.contains(&home.machine().display().to_string())),
            "{gaps:?}"
        );

        // The other engineer, named as this process's engineer, sees their own list and not mine.
        home.set_more("HARNESS_ENGINEER", "other");
        let theirs_only = preview().unwrap();
        let theirs_ids: Vec<&str> = theirs_only["ready"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert_eq!(theirs_ids, vec!["T-theirs"], "{theirs_only}");
        assert!(theirs_only["gaps"].as_array().unwrap().is_empty());
        assert!(!theirs_only.to_string().contains("T-mine"), "{theirs_only}");
    }

    #[test]
    fn harm_propagates_once_per_source_and_beats_four_hours_of_waiting() {
        let mut home = Home::new("global-harm-");
        let mut urgent = task(&home, "T-a", &[]);
        urgent.urgent = Some(true);
        let mut harm = task(&home, "T-b", &["T-c", "T-d"]);
        harm.harm = "now".into();
        harm.why_urgent = "Checkout requests are failing in production".into();
        let mut old = task(&home, "T-old", &[]);
        old.created = "2026-01-01T00:00:00Z".into();
        let all = vec![
            urgent,
            harm,
            task(&home, "T-c", &["T-e"]),
            task(&home, "T-d", &["T-e"]),
            task(&home, "T-e", &[]),
            old,
        ];
        let now = util::parse_iso("2026-01-01T04:00:00Z").unwrap();
        let result = rank(&all, now).unwrap();
        let rows = &result["ready"];
        assert_eq!(rows[0]["id"], "T-e");
        assert_eq!(rows[0]["priority"], "P0");
        assert_eq!(rows[0]["harm_sources"], json!(["T-b"]));
        let others = &rows.as_array().unwrap()[1..];
        assert!(others
            .iter()
            .all(|r| r["priority"] != "P0" && r["harm"] == false));
        let old = others.iter().find(|r| r["id"] == "T-old").unwrap();
        assert_eq!(old["wait_bonus"], 4);

        home.set_more("HARNESS_PRIORITY_LEGACY", "1");
        let rollback = rank(&all, now).unwrap();
        let rows = &rollback["ready"];
        assert_eq!(rows[0]["id"], "T-old");
        assert_eq!(rows[0]["promoted"], true);
        assert_eq!(rows[1]["id"], "T-e");
        assert_eq!(rows[1]["harm_sources"], json!(["T-b"]));
        assert_eq!(rows[2]["priority"], "P0");
        assert_eq!(rows[2]["harm"], false);
    }

    #[test]
    fn tied_work_uses_the_same_future_deadline_on_both_surfaces() {
        let home = Home::new("global-ties-");
        let now = util::parse_iso("2026-01-01T04:00:00Z").unwrap();
        let a = task(&home, "T-a", &[]);
        let mut b = task(&home, "T-b", &[]);
        b.deadline = Some("2026-01-01T05:00:00Z".into());
        let mut all = vec![a, b];
        let preview = rank(&all, now).unwrap();
        order::sort(&mut all, now);
        assert_eq!(all[0].id, "T-b");
        assert_eq!(preview["ready"][0]["id"], all[0].id);
    }

    #[test]
    fn waiting_is_capped_and_counts_only_after_dependencies_finish() {
        let home = Home::new("global-wait-");
        let now = util::parse_iso("2026-01-02T04:00:00Z").unwrap();
        let mut done = task(&home, "T-done", &[]);
        done.state = "done".into();
        done.closed = Some("2026-01-02T02:30:00Z".into());
        let mut old = task(&home, "T-old", &[]);
        old.updated = "2026-01-02T02:00:00Z".into();
        let recent = task(&home, "T-recent", &["T-done"]);
        let mut deferred = task(&home, "T-deferred", &[]);
        deferred.important = false;
        let mut all = vec![done, old, recent, deferred];
        let r = rank(&all, now).unwrap();
        priority::attach(&mut all, now);
        let mut visible = vec![&all[2], &all[1]];
        order::sort(&mut visible, now);
        assert_eq!(visible[0].id, "T-old");
        for (i, task) in visible.iter().enumerate() {
            assert_eq!(r["ready"][i]["id"], task.id);
            assert_eq!(r["ready"][i]["score"], priority::evaluate(task, now).score);
        }
        assert_eq!(r["ready"][0]["id"], "T-old");
        assert_eq!(r["ready"][0]["wait_bonus"], 2);
        assert_eq!(r["ready"][1]["id"], "T-recent");
        assert_eq!(r["ready"][1]["wait_bonus"], 1);
        assert_eq!(r["waiting"][0]["id"], "T-deferred");
        assert_eq!(r["waiting"][0]["priority"], "P3");
    }

    #[test]
    fn a_commitment_lifts_its_prerequisite_without_requesting_preemption() {
        let home = Home::new("global-commitment-");
        let now = util::parse_iso("2026-01-02T04:00:00Z").unwrap();
        let mut delivery = task(&home, "T-delivery", &["T-build"]);
        delivery.why_important = "Customer release depends on the build".into();
        let old = task(&home, "T-old", &[]);
        let mut build = task(&home, "T-build", &[]);
        build.updated = util::iso(now);
        let r = rank(&[old, build, delivery], now).unwrap();
        assert_eq!(r["ready"][0]["id"], "T-build");
        assert_eq!(r["ready"][0]["priority"], "P1");
        assert_eq!(r["ready"][0]["harm"], false);
        assert_eq!(r["waiting"][0]["id"], "T-delivery");
    }

    #[test]
    fn preview_is_stable_and_separates_corrupt_paused_busy_and_cyclic_tasks() {
        let mut home = Home::new("global-snapshot-");
        home.set_more("HARNESS_NOW", "2026-01-01T04:00:00Z");
        let mut active = task(&home, "T-active", &[]);
        active.state = "active".into();
        let mut busy = task(&home, "T-busy", &[]);
        busy.root = active.root.clone();
        let mut paused = task(&home, "T-paused", &[]);
        paused.state = "paused".into();
        let mut cycle = task(&home, "T-x", &["T-y"]);
        cycle.harm = "now".into();
        cycle.why_urgent = "Orders are failing in production".into();
        for t in [
            active,
            busy,
            paused,
            cycle,
            task(&home, "T-y", &["T-x"]),
            task(&home, "T-good", &[]),
        ] {
            save(&t);
        }
        let broken = tasks::task_dir("T-bad");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join(tasks::TASK_FILE), "{").unwrap();
        let path = tasks::task_dir("T-good").join(tasks::TASK_FILE);
        let before = std::fs::read(&path).unwrap();
        let result = preview().unwrap();
        assert_eq!(result, preview().unwrap());
        assert_eq!(result["ready"].as_array().unwrap().len(), 1);
        assert_eq!(result["ready"][0]["id"], "T-good");
        assert_eq!(result["waiting"].as_array().unwrap().len(), 5);
        assert_eq!(result["gaps"].as_array().unwrap().len(), 1);
        assert_eq!(std::fs::read(path).unwrap(), before);
    }

    #[test]
    fn only_explicit_shared_actions_are_coalesced_and_harm_follows_the_leader() {
        let home = Home::new("global-shared-");
        let dir = home.engineer().join("governance");
        std::fs::create_dir_all(&dir).unwrap();
        let ledger = json!({"schema":1,"paused":false,"reviewed":{},"cursor":"","pending":{},
            "last_import":0,"batch":null,"operations":[{"id":"merge-1","kind":"merge","active":true,
            "tasks":["T-a","T-b"],"title":"","project":"","reason":"","at":"","revision":"",
            "versions":{},"boundaries":{},"text":"","scope":"","reversible":true,"depends":[]}]});
        std::fs::write(dir.join("ledger.json"), ledger.to_string()).unwrap();
        let leader = task(&home, "T-a", &[]);
        let mut other = task(&home, "T-b", &[]);
        other.root = leader.root.clone();
        other.harm = "now".into();
        other.why_urgent = "Orders are failing in production".into();
        let independent = task(&home, "T-c", &[]);
        let now = util::parse_iso("2026-01-01T04:00:00Z").unwrap();
        let mut all = vec![leader, other, independent];
        priority::attach(&mut all, now);
        assert_eq!(tasks::priority(&all[0], Some(now)), "P0");
        for t in &mut all {
            t.priority_support = None;
        }
        let result = rank(&all, now).unwrap();
        assert_eq!(result["ready"].as_array().unwrap().len(), 2);
        assert_eq!(result["ready"][0]["id"], "T-a");
        assert_eq!(result["ready"][0]["harm_sources"], json!(["T-b"]));
        assert_eq!(result["ready"][0]["priority"], "P0");
        assert_eq!(result["waiting"][0]["queue_leader"], "T-a");
    }

    #[test]
    fn a3_preview_explains_chain_and_ordering_basis_and_stays_stable() {
        let mut home = Home::new("global-a3-");
        home.set_more("HARNESS_NOW", "2026-01-02T04:00:00Z");
        // T-root is done, T-mid needs T-root (ready), T-leaf needs T-mid (waiting),
        // T-loop-a and T-loop-b need each other, and T-gone needs a missing task.
        let mut done = task(&home, "T-root", &[]);
        done.state = "done".into();
        done.closed = Some("2026-01-01T12:00:00Z".into());
        let mid = task(&home, "T-mid", &["T-root"]);
        let leaf = task(&home, "T-leaf", &["T-mid"]);
        let a = task(&home, "T-loop-a", &["T-loop-b"]);
        let b = task(&home, "T-loop-b", &["T-loop-a"]);
        let gone = task(&home, "T-gone", &["T-missing"]);
        for t in [done, mid, leaf, a, b, gone] {
            save(&t);
        }
        let first = preview().unwrap();
        let second = preview().unwrap();
        // Byte-for-byte identical JSON for the same snapshot.
        assert_eq!(first.to_string(), second.to_string());
        assert_eq!(first["ranking"], json!("priority"));
        let ready = &first["ready"];
        assert_eq!(ready[0]["id"], "T-mid", "{first}");
        let basis = ready[0]["ordering_basis"].as_array().unwrap();
        assert!(
            basis[0]
                .as_str()
                .unwrap()
                .starts_with("priority P2 (default): ordinary work"),
            "{basis:?}"
        );
        assert!(
            basis
                .iter()
                .any(|line| line.as_str().unwrap().starts_with("score ")),
            "{basis:?}"
        );
        assert!(
            basis
                .iter()
                .any(|line| line.as_str().unwrap().starts_with("wait bonus ")),
            "{basis:?}"
        );
        assert!(
            basis
                .iter()
                .any(|line| line.as_str().unwrap().contains("dependencies done: T-root")),
            "{basis:?}"
        );
        // The chain names the ready dependency and stops at the done root.
        assert_eq!(
            ready[0]["dependency_chain"],
            json!(["T-mid needs T-root (done)"])
        );
        // A waiting dependent's chain walks to its root, not just one hop.
        let leaf = row(&first, "waiting", "T-leaf");
        assert_eq!(
            leaf["dependency_chain"],
            json!(["T-leaf needs T-mid (queued)", "T-mid needs T-root (done)"])
        );
        // A cycle is named where it closes and does not hang or expand forever.
        let loop_a = row(&first, "waiting", "T-loop-a");
        assert_eq!(
            loop_a["dependency_chain"],
            json!([
                "T-loop-a needs T-loop-b (queued)",
                "T-loop-b needs T-loop-a (queued, cycle)"
            ])
        );
        assert_eq!(loop_a["cycle"], json!(["T-loop-a", "T-loop-b", "T-loop-a"]));
        // A missing dependency is named as missing.
        let gone = row(&first, "waiting", "T-gone");
        assert_eq!(
            gone["dependency_chain"],
            json!(["T-gone needs T-missing (missing)"])
        );
    }

    #[test]
    fn a3_rec05_rows_carry_basis_with_damage_and_pairs() {
        let home = Home::new("global-a3-rec05-");
        let now = util::parse_iso("2026-01-05T12:00:00Z").unwrap();
        let mut old = task(&home, "T-old", &[]);
        old.created = "2026-01-05T06:00:00Z".into();
        old.updated = "2026-01-05T06:00:00Z".into();
        let mut hurt = task(&home, "T-hurt", &[]);
        hurt.created = "2026-01-05T11:50:00Z".into();
        hurt.updated = "2026-01-05T11:50:00Z".into();
        hurt.harm = "now".into();
        hurt.why_urgent = "Orders are failing in production".into();
        let report = rank_with(&[old, hurt], now, true).unwrap();
        assert_eq!(report["ranking"], json!("rec05"));
        let ready = report["ready"].as_array().unwrap();
        assert_eq!(ready[0]["id"], "T-old");
        let basis = ready[0]["ordering_basis"].as_array().unwrap();
        assert!(
            basis
                .iter()
                .any(|line| line.as_str().unwrap().starts_with("排序依据：已提升")),
            "{basis:?}"
        );
        assert!(
            basis.iter().any(|line| line
                .as_str()
                .unwrap()
                .starts_with("实际损害 0 = 直接 0 + 继承 0")),
            "{basis:?}"
        );
        let basis = ready[1]["ordering_basis"].as_array().unwrap();
        assert!(
            basis.iter().any(|line| line
                .as_str()
                .unwrap()
                .starts_with("实际损害 5 = 直接 5 + 继承 0（来源：T-hurt）")),
            "{basis:?}"
        );
        assert!(
            basis
                .iter()
                .any(|line| line.as_str().unwrap().starts_with("排在 T-old 之后：")),
            "{basis:?}"
        );
        assert_eq!(
            ready[1]["dependency_chain"],
            json!(["T-hurt has no dependencies"])
        );
    }

    #[test]
    fn rec05_a_cycle_blocks_both_sides_names_the_loop_and_leaves_independent_work_runnable() {
        let home = Home::new("rec05-cycle-");
        let now = util::parse_iso("2026-01-05T08:00:00Z").unwrap();
        let mut a = task(&home, "T-a", &["T-b"]);
        a.harm = "now".into();
        a.why_urgent = "Orders are failing in production".into();
        let b = task(&home, "T-b", &["T-a"]);
        let c = task(&home, "T-c", &[]);
        let all = vec![a, b, c];
        let report = rank_with(&all, now, true).unwrap();
        let ready: Vec<&str> = report["ready"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ready,
            vec!["T-c"],
            "an independent task still runs: {report}"
        );
        let waiting = report["waiting"].as_array().unwrap();
        let row = |id: &str| waiting.iter().find(|row| row["id"] == id).unwrap();
        assert_eq!(row("T-a")["cycle"], json!(["T-a", "T-b", "T-a"]));
        assert_eq!(row("T-b")["cycle"], json!(["T-b", "T-a", "T-b"]));
        for id in ["T-a", "T-b"] {
            let reasons: Vec<&str> = row(id)["reasons"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r.as_str().unwrap())
                .collect();
            assert!(
                reasons
                    .iter()
                    .any(|reason| reason.starts_with("死锁：") && reason.contains("→")),
                "{id} must name the loop: {reasons:?}"
            );
        }
        // The harm on T-a reaches the unit that blocks it, counted once.
        assert_eq!(row("T-b")["rec05_damage"]["total"], json!(5));
        assert_eq!(row("T-a")["rec05_damage"]["total"], json!(5));
    }

    #[test]
    fn rec05_a_p0_label_without_observed_harm_ranks_behind_damage_and_promoted_waiting() {
        let home = Home::new("rec05-label-");
        let now = util::parse_iso("2026-01-05T12:00:00Z").unwrap();
        let mut old = task(&home, "T-old", &[]);
        old.created = "2026-01-05T06:00:00Z".into();
        old.updated = "2026-01-05T06:00:00Z".into();
        let mut hurt = task(&home, "T-hurt", &[]);
        hurt.created = "2026-01-05T11:50:00Z".into();
        hurt.updated = "2026-01-05T11:50:00Z".into();
        hurt.harm = "now".into();
        hurt.why_urgent = "Orders are failing in production".into();
        let mut urgent = task(&home, "T-urgent", &[]);
        urgent.created = "2026-01-05T11:55:00Z".into();
        urgent.updated = "2026-01-05T11:55:00Z".into();
        urgent.urgent = Some(true);
        urgent.important = true;
        let mut window = task(&home, "T-window", &[]);
        window.created = "2026-01-05T11:56:00Z".into();
        window.updated = "2026-01-05T11:56:00Z".into();
        window.critical_at = "2026-01-05T11:30:00Z".into();
        window.deadline = Some("2026-01-05T13:00:00Z".into());
        window.why_urgent = "The only filing window closes at 13:00".into();
        let all = vec![old, hurt, urgent, window];
        let report = rank_with(&all, now, true).unwrap();
        let ready = report["ready"].as_array().unwrap();
        let ids: Vec<&str> = ready
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        // T-urgent (an explicit urgent flag) and T-window (P0 by its hard window) are both P0 by
        // the priority model, yet declare no observed harm: their damage is 0 and REC-05 does
        // not let a label pass either the harmed task or the promoted waiting one. Between the
        // two zero-damage tasks, the one that became ready earlier (T-urgent) goes first.
        assert_eq!(
            ids,
            vec!["T-old", "T-hurt", "T-urgent", "T-window"],
            "{report}"
        );
        // A bare urgent flag is no longer P0 under the priority model; the hard window is.
        assert_eq!(ready[2]["priority"], "P2");
        assert_eq!(ready[2]["priority_review"], json!(true));
        assert_eq!(ready[3]["priority"], "P0");
        assert_eq!(ready[2]["rec05_damage"]["total"], json!(0));
        assert_eq!(ready[3]["rec05_damage"]["total"], json!(0));
        assert_eq!(ready[1]["rec05_damage"]["total"], json!(5));
        assert_eq!(ready[0]["lane"], json!("promoted"));
        assert_eq!(ready[1]["lane"], json!("damage"));
        assert_eq!(
            ready[1]["ahead"],
            json!({"key": "T-old", "because": "a-promoted"})
        );
        assert_eq!(
            ready[2]["ahead"],
            json!({"key": "T-hurt", "because": "more-damage"})
        );
        assert_eq!(
            ready[3]["ahead"],
            json!({"key": "T-urgent", "because": "older"})
        );
    }

    #[test]
    fn rec05_a_waiting_task_is_promoted_at_four_hours_and_no_later_arrival_overtakes_it() {
        let home = Home::new("rec05-flood-");
        // The waiting task became ready an hour before the first arrival, so its promotion
        // comes first even among units that are promoted later.
        let start = util::parse_iso("2026-01-05T08:00:00Z").unwrap();
        let low_ready = start - chrono::TimeDelta::hours(1);
        let mut low = task(&home, "T-low", &[]);
        low.created = util::iso(low_ready);
        low.updated = util::iso(low_ready);
        let mut all = vec![low];
        let mut arrivals = 0_u32;
        let mut step = 0_u32;
        while step < 12 {
            let at = start + chrono::TimeDelta::minutes(20 * step as i64);
            let mut high = task(&home, &format!("T-high-{step}"), &[]);
            high.created = util::iso(at);
            high.updated = util::iso(at);
            high.harm = "now".into();
            high.why_urgent = "Orders are failing in production".into();
            all.push(high);
            arrivals += 1;
            // The arrival is ready at `at`; time moves on a second past it.
            let as_of = at + chrono::TimeDelta::seconds(1);
            let report = rank_with(&all, as_of, true).unwrap();
            let ready = report["ready"].as_array().unwrap();
            let position = ready.iter().position(|row| row["id"] == "T-low").unwrap();
            let overtakers = position as u32;
            assert!(
                overtakers <= arrivals,
                "step {step}: {overtakers} overtakers > {arrivals} arrivals in the window"
            );
            if as_of < low_ready + chrono::TimeDelta::seconds(14_400) {
                assert_eq!(ready[position]["lane"], json!("damage"));
                assert_eq!(ready[position]["rec05_damage"]["total"], json!(0));
                assert!(position > 0, "higher damage goes first before promotion");
            } else {
                assert_eq!(ready[position]["lane"], json!("promoted"));
                assert_eq!(
                    position, 0,
                    "promoted first, and its 07:00 wait is the oldest"
                );
            }
            step += 1;
        }
        // Exactly four hours after it became ready: promoted, first, ahead of every arrival.
        let due = low_ready + chrono::TimeDelta::seconds(14_400);
        let report = rank_with(&all, due, true).unwrap();
        let ready = report["ready"].as_array().unwrap();
        assert_eq!(ready[0]["id"], "T-low", "{ready:?}");
        assert_eq!(ready[0]["lane"], json!("promoted"));
        assert_eq!(ready[0]["promoted"], json!(true));
        assert!(ready[0]["waiting"].as_i64().unwrap() >= 14_400);
        // The first arrival became ready an hour later, so it has waited only three hours.
        assert_eq!(ready[1]["id"], "T-high-0", "{ready:?}");
        assert_eq!(ready[1]["lane"], json!("damage"));
        assert_eq!(
            ready[0]["behind"],
            json!({"key": "T-high-0", "because": "a-promoted"})
        );
        // An arrival after promotion sits behind it, whatever its damage.
        let mut late = task(&home, "T-late", &[]);
        late.created = "2026-01-05T12:10:00Z".into();
        late.updated = "2026-01-05T12:10:00Z".into();
        late.harm = "now".into();
        late.why_urgent = "Orders are failing in production".into();
        all.push(late);
        let after = util::parse_iso("2026-01-05T12:10:00Z").unwrap();
        let report = rank_with(&all, after, true).unwrap();
        let ready = report["ready"].as_array().unwrap();
        assert_eq!(ready[0]["id"], "T-low", "{ready:?}");
        let late_at = ready.iter().position(|row| row["id"] == "T-late").unwrap();
        assert!(late_at > 0, "the late arrival is behind the promoted one");
        // The starvation bound: every unit still ahead of T-low after promotion became ready
        // inside [T-low ready, T-low ready + promote_after) — the overtakers are bounded by the
        // units that became ready in that window (12 arrivals here, 0 in the window before the
        // arrival and 12 inside it), and never by later ones.
        let window = (low_ready, low_ready + chrono::TimeDelta::seconds(14_400));
        let ahead: Vec<&str> = ready
            .iter()
            .take_while(|row| row["id"] != "T-low")
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert!(ahead.len() <= 12, "{ahead:?} ahead of the promoted task");
        for id in ahead {
            let ready_since = util::parse_iso(
                ready[ready.iter().position(|r| r["id"] == id).unwrap()]["ready_since"]
                    .as_str()
                    .unwrap(),
            )
            .unwrap();
            assert!(
                ready_since < window.1,
                "{id} became ready after the promotion window"
            );
        }
    }

    #[test]
    fn rec05_deadlock_still_allows_independent_work() {
        let home = Home::new("global-cycle-");
        let fixture: Value = serde_json::from_str(include_str!(
            "../../experiments/rec-05/fixtures/counter-deadlock.json"
        ))
        .unwrap();
        let events = fixture["events"].as_array().unwrap();
        let key = |e: &Value| {
            format!(
                "{}:item={}",
                e["what"].as_str().unwrap(),
                e["scope"]["item"].as_str().unwrap()
            )
        };
        let ids: BTreeMap<_, _> = events
            .iter()
            .filter(|e| e["kind"] == "request")
            .map(|e| (key(e), e["task"].as_str().unwrap()))
            .collect();
        let mut all = vec![];
        for event in events.iter().filter(|e| e["kind"] == "request") {
            let needs: Vec<_> = event["requires"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|k| ids[k.as_str().unwrap()])
                .collect();
            let mut t = task(&home, ids[&key(event)], &needs);
            t.created = event["at"].as_str().unwrap().into();
            if events
                .iter()
                .any(|e| e["task"] == t.id && e["kind"] == "harm")
            {
                t.harm = "now".into();
                t.why_urgent = "Orders are failing in production".into();
            }
            all.push(t);
        }
        let result = rank(
            &all,
            util::parse_iso(events.last().unwrap()["at"].as_str().unwrap()).unwrap(),
        )
        .unwrap();
        let expected = &fixture["expect"];
        assert_eq!(
            result["ready"].as_array().unwrap().len() as u64,
            expected["counts"]["ready"]
        );
        assert_eq!(
            result["ready"][0]["id"],
            ids[expected["dispatch"][0]["key"].as_str().unwrap()]
        );
        assert_eq!(result["waiting"][1]["harm_sources"], json!(["T-1"]));
    }
}

#[cfg(test)]
mod priority_replay {
    use super::*;
    use crate::testutil::Home;

    #[test]
    fn first_executable_task_agrees_with_independent_scenarios() {
        let _home = Home::new("priority-held-out-");
        let now = util::parse_iso("2026-12-30T21:51:32Z").unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../tests/priority-scenarios.json")).unwrap();
        assert_eq!(cases.len(), 20);
        for case in cases {
            let mut all: Vec<Task> = serde_json::from_value(case["tasks"].clone()).unwrap();
            for task in &mut all {
                let dir = _home.dir.path().join(&task.id);
                std::fs::create_dir_all(&dir).unwrap();
                task.root = dir.display().to_string();
            }
            let report = rank(&all, now).unwrap();
            assert_eq!(
                report["ready"][0]["id"], case["expected"],
                "{}: {report}",
                case["name"]
            );
            crate::priority::attach(&mut all, now);
            crate::order::sort(&mut all, now);
            let first = all
                .iter()
                .find(|t| {
                    report["ready"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|r| r["id"] == t.id)
                })
                .unwrap();
            assert_eq!(first.id, case["expected"], "board: {}", case["name"]);
        }
    }
}
