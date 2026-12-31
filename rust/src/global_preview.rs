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
    let (all, mut gaps) = governance::inventory()?;
    gaps.sort();
    let mut report = rank(&all, util::try_now()?)?;
    report["gaps"] = json!(gaps);
    Ok(report)
}

fn rank(all: &[Task], now: Moment) -> Result<Value> {
    let by_id: BTreeMap<_, _> = all.iter().map(|t| (t.id.as_str(), t)).collect();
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
    for task in all
        .iter()
        .filter(|t| tasks::OPEN_STATES.contains(&t.state.as_str()))
    {
        let mut row = json!({"id":task.id, "root":task.root, "state":task.state,
            "deadline":task.deadline});
        queue.annotate(task, all, &mut row);
        rows.insert(task.id.as_str(), row);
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
        let occupied =
            !t.session.is_empty() || lanes.iter().any(|l| l.task == id && l.phase != "ended");
        row["occupied"] = json!(occupied || t.state == "active");
        if t.state != "queued" {
            reasons.push(t.state.clone());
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
            if !root.is_absolute() || !root.is_dir() {
                reasons.push("workspace unavailable".into());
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
    if !legacy {
        let stated = order::stated_ids();
        order::apply_stated(&mut ready, |((level, _, _, _, _, _, id), _)| {
            if *level == "P0" {
                return None;
            }
            stated.iter().position(|named| named == *id)
        });
    }
    let mut report = json!({"ready":ready.into_iter().map(|(_,r)|r).collect::<Vec<_>>(),
        "waiting":waiting});
    if legacy {
        report["promote_after_seconds"] = json!(14_400);
    }
    Ok(report)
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
