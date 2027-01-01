use crate::{
    gc_runtime, paths,
    tasks::{self, Task},
    util,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn terminal(t: &Task) -> bool {
    matches!(t.state.as_str(), "done" | "cancelled" | "integrated")
}
pub(crate) fn project(t: &Task) -> &str {
    let raw = t.id.strip_prefix("T-").unwrap_or(&t.id);
    raw.split_once("-20").map_or(raw, |(name, _)| name)
}
pub(crate) fn proposals(
    pool: &BTreeMap<String, Task>,
    runtime: Option<&str>,
) -> (String, Vec<Vec<String>>, Vec<String>) {
    let rows: Vec<Value> = pool
        .values()
        .map(|t| {
            let status = if terminal(t) { "CLOSED" } else { "OPEN" };
            let title: String = t.title.chars().take(85).collect();
            let label = format!("{} {} {} {}", project(t), status, t.state, title);
            json!({"portfolio":true,"id":t.id,"title":label})
        })
        .collect();
    gc_runtime::suggest(runtime, &Value::Array(rows))
}

type Pool = BTreeMap<String, Task>;
pub(crate) fn protected(pool: &Pool) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for t in pool.values().filter(|t| !terminal(t)) {
        ids.extend(
            t.needs
                .iter()
                .chain(t.parent.iter())
                .chain(&t.forks)
                .cloned(),
        );
    }
    ids
}

// Only count a local merge receipt for the current project and matching branch.
// A closed issue, a missing checkout or a semantic match cannot settle open work.
pub(crate) fn merges() -> BTreeMap<String, String> {
    let mut receipts = BTreeMap::new();
    let Ok(cwd) = std::env::current_dir() else {
        return receipts;
    };
    let Some(root) = util::git_toplevel(&cwd) else {
        return receipts;
    };
    let project = paths::Project::new(&root).id();
    let (status, lines, _) = util::git_ask(
        &root,
        &[
            "log",
            "--first-parent",
            "--merges",
            "--format=%H %s",
            "origin/main",
            "--",
        ],
    );
    if status == 0 {
        for line in lines.lines() {
            let Some((sha, rest)) = line.split_once(" Merge pull request #") else {
                continue;
            };
            let Some((pr, source)) = rest.split_once(" from ") else {
                continue;
            };
            let Some((_, branch)) = source.split_once('/') else {
                continue;
            };
            receipts.insert(format!("{project}#{pr}@{branch}"), sha.to_string());
        }
    }
    receipts
}
// Only a branch delivered into this project's mainline can supersede an
// attested task. Reject abbreviated IDs that are not unambiguously commits.
fn delivered(t: &Task, receipts: &BTreeMap<String, String>) -> Option<String> {
    if !matches!(t.state.as_str(), "queued" | "active" | "stalled")
        || t.branch.is_empty()
        || t.urgent == Some(true)
        || !t.needs.is_empty()
        || !t.forks.is_empty()
        || t.blocked.is_some()
        || t.dod.is_empty()
        || t.dod
            .iter()
            .any(|d| d.status != "attested" || d.evidence.trim().is_empty())
    {
        return None;
    }
    let prefix = format!("{}#", project(t));
    let suffix = format!("@{}", t.branch);
    let heads: BTreeSet<_> = t
        .dod
        .iter()
        .map(|d| d.head.as_deref().unwrap_or(""))
        .collect();
    if !heads
        .iter()
        .all(|h| matches!(h.len(), 12 | 40 | 64) && h.bytes().all(|x| x.is_ascii_hexdigit()))
    {
        return None;
    }
    let cwd = std::env::current_dir().ok()?;
    for (key, sha) in receipts {
        if !key.starts_with(&prefix) || !key.ends_with(&suffix) {
            continue;
        }
        if heads.iter().all(|head| {
            util::git_ask(
                &cwd,
                &["merge-base", "--is-ancestor", head, &format!("{sha}^2")],
            )
            .0 == 0
        }) {
            return Some(format!(
                "attested work merged as {key} at {sha}; original verdict unchanged"
            ));
        }
    }
    None
}

pub(crate) fn reason(t: &Task, receipts: &BTreeMap<String, String>) -> Option<String> {
    if t.state == "cancelled" {
        return Some("cancelled".into());
    }
    // A merge does not prove a CI run passed, or that someone was notified.
    if t.dod.iter().any(|d| d.status == "open") || t.hold.is_some() {
        return None;
    }
    if t.state == "done" {
        let summary = t.summary.to_lowercase();
        if [
            "未合并",
            "待合并",
            "待 owner",
            "待验收",
            "未部署",
            "未发布",
            "未验证",
            "still open",
            "still queued",
            "pending",
            "pr open",
        ]
        .iter()
        .any(|word| summary.contains(word))
        {
            return None;
        }
        return Some("done".into());
    }
    if let Some(proof) = delivered(t, receipts) {
        return Some(proof);
    }
    if !matches!(t.state.as_str(), "queued" | "paused" | "stalled")
        || t.branch.is_empty()
        || t.urgent == Some(true)
        || !t.needs.is_empty()
        || !t.forks.is_empty()
    {
        return None;
    }
    static MERGE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re=MERGE.get_or_init(||regex::Regex::new(r"^(?:Watch CI on PR #(\d+) \([^)]*\) until checks conclude|Wait for PR #(\d+) CI on head [a-f0-9]+ and merge after review|Merge origin/main into PR #(\d+) (?:again \([^)]*\)|branch and push a mergeable head))$").unwrap());
    let captures = re.captures(&t.title)?;
    let number = captures.iter().skip(1).flatten().next()?.as_str();
    let key = format!("{}#{number}@{}", project(t), t.branch);
    receipts
        .get(&key)
        .map(|sha| format!("superseded by merged PR {key} at {sha}; original verdict unchanged"))
}

// The management view is built only after archive decisions. It cannot
// discharge a review, change a task state or authorize a deletion.
pub(crate) fn organize(pool: &Pool, view: &mut Value, runtime: Option<&str>) -> String {
    let mut rows = vec![];
    for bucket in ["review", "backlog"] {
        for id in view["buckets"][bucket]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let t = &pool[id];
            let label = format!(
                "{} {bucket} {} {}",
                project(t),
                t.state,
                util::one_line(&t.title, 100)
            );
            rows.push(json!({"management":true,"id":id,"title":label}));
        }
    }
    let (mode, ids, notes) = gc_runtime::suggest(runtime, &Value::Array(rows));
    if !ids.is_empty() {
        let groups = ids
            .into_iter()
            .zip(notes)
            .map(|(ids, note)| (ids, vec![note]))
            .collect::<Vec<_>>();
        view["goals"] = management(pool, &view["buckets"], &groups);
    }
    view["goal_source"] = json!(mode);
    mode
}

fn management(pool: &Pool, buckets: &Value, groups: &[(Vec<String>, Vec<String>)]) -> Value {
    let ids = |key: &str| {
        buckets[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect::<BTreeSet<_>>()
    };
    let review = ids("review");
    let mut pending = ids("backlog");
    pending.extend(review.iter().cloned());
    let mut goals = vec![];
    let mut add = |label: &str, mut tasks: Vec<String>| {
        tasks.sort_by_key(|k| !review.contains(k));
        let first = &tasks[0];
        let count = tasks.iter().filter(|k| review.contains(*k)).count();
        let project = project(&pool[first]);
        // Some runners echo the input columns before the actual goal.
        let label = label
            .strip_prefix(project)
            .and_then(|suffix| suffix.split_once(['｜', '：']))
            .filter(|(prefix, name)| {
                !name.trim().is_empty()
                    && prefix
                        .split_whitespace()
                        .flat_map(|s| s.split('+'))
                        .all(|part| {
                            matches!(
                                part,
                                "review"
                                    | "backlog"
                                    | "queued"
                                    | "active"
                                    | "done"
                                    | "integrated"
                                    | "stalled"
                                    | "cancelled"
                                    | "/"
                            )
                        })
            })
            .map_or(label, |(_, name)| name.trim());
        goals.push(json!({
            "project":project,"goal":label,"tasks":tasks,
            "review_count":count,"next_task":first
        }));
    };
    for (members, notes) in groups {
        let Some(first) = members.iter().find(|k| pending.contains(*k)) else {
            continue;
        };
        if members.iter().any(|k| {
            pool.get(k)
                .is_none_or(|t| project(t) != project(&pool[first]))
        }) {
            continue;
        }
        let tasks = members
            .iter()
            .filter(|k| pending.remove(*k))
            .cloned()
            .collect();
        add(notes.first().unwrap_or(&pool[first].title), tasks);
    }
    let mut missing: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for k in pending {
        missing.entry(project(&pool[&k])).or_default().push(k);
    }
    for tasks in missing.into_values() {
        add("待分配目标", tasks);
    }
    Value::Array(goals)
}

pub(crate) fn dashboard(pool: &Pool, groups: &[(Vec<String>, Vec<String>)]) -> Value {
    let mut buckets: BTreeMap<String, Vec<String>> = BTreeMap::new();

    let mut open: Vec<_> = pool.values().filter(|t| !terminal(t)).collect();
    open.sort_by_key(|t| {
        (
            t.urgent != Some(true),
            !t.important,
            std::cmp::Reverse(t.updated.clone()),
            t.deadline.clone(),
        )
    });
    let moment = util::now();
    let mut now = 0;
    let mut next = 0;

    let mut list =
        |key: &str, id: &String| buckets.entry(key.to_string()).or_default().push(id.clone());
    for t in open {
        let key = if t.state == "blocked"
            || t.state == "paused"
            || !t.needs.is_empty()
                && !t
                    .needs
                    .iter()
                    .all(|id| pool.get(id).is_some_and(|d| d.state == "done"))
        {
            "waiting"
        } else if t.state == "stalled" {
            "review"
        } else if t.urgent != Some(true)
            && t.state == "queued"
            && chrono::DateTime::parse_from_rfc3339(&t.updated)
                .is_ok_and(|at| moment.signed_duration_since(at).num_days() >= 7)
            && t.deadline.is_none()
        {
            "dormant"
        } else if t.urgent == Some(true) || t.state == "active" && now < 3 {
            now += 1;
            "now"
        } else if next < 7 {
            next += 1;
            "next"
        } else {
            "backlog"
        };
        list(key, &t.id);
    }
    for t in pool.values().filter(|t| terminal(t)) {
        list("review", &t.id)
    }
    let buckets = json!(buckets);
    let goals = management(pool, &buckets, groups);
    json!({"remaining":pool.len(),"buckets":buckets,"goals":goals})
}

pub(crate) fn review_path() -> std::path::PathBuf {
    paths::home().join("portfolio.json")
}

// Recompute on read. The saved review supplies labels only, never eligibility.
pub(crate) fn brief() -> Option<String> {
    let saved = util::read_json(&review_path()).ok().flatten();
    if saved.is_none() {
        let index = util::read_json(&paths::tasks_dir().join("index.json")).ok()??;
        if index.as_object()?.len() <= 20 {
            return None;
        }
        return Some(format!(
            "{} records across projects. Review: harness gc --tasks --all --dry-run",
            index.as_object()?.len()
        ));
    }
    let pool: Pool = tasks::all_tasks()
        .ok()?
        .into_iter()
        .map(|t| (t.id.clone(), t))
        .collect();
    let mut groups = Vec::new();
    let mut seen = BTreeSet::new();
    for group in saved?["goals"].as_array()? {
        let ids = group["tasks"]
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .filter(|id| pool.contains_key(*id))
            .map(String::from)
            .collect::<Vec<_>>();
        seen.extend(ids.iter().cloned());
        groups.push((ids, vec![group["goal"].as_str()?.to_owned()]));
    }
    groups.extend(
        pool.keys()
            .filter(|id| !seen.contains(*id))
            .map(|id| (vec![id.clone()], vec![])),
    );
    let view = dashboard(&pool, &groups);
    let bucket = |key: &str| view["buckets"][key].as_array().map(Vec::len).unwrap_or(0);
    let mut line = format!(
        "Portfolio: {} now, {} next, {} waiting, {} backlog, {} goals covering backlog and review, {} to review.",
        bucket("now"),
        bucket("next"),
        bucket("waiting"),
        bucket("backlog"),
        view["goals"].as_array()?.len(),
        bucket("review")
    );
    line.push_str(&format!(" {} dormant.", bucket("dormant")));
    for key in ["now", "next"] {
        for id in view["buckets"][key].as_array().into_iter().flatten() {
            let t = pool.get(id.as_str()?)?;
            line.push_str(&format!(
                "\n  {key} · {} ({})",
                util::one_line(&t.title, 70),
                t.id
            ));
        }
    }
    for g in view["goals"].as_array()?.iter().take(15) {
        let first = pool.get(g["next_task"].as_str()?)?;
        line.push_str(&format!(
            "\n  {} · {} ({} tasks, {} review) · {} {} ({})",
            project(first),
            util::one_line(g["goal"].as_str()?, 60),
            g["tasks"].as_array()?.len(),
            g["review_count"],
            if g["review_count"] != 0 {
                "Review"
            } else {
                "Next"
            },
            util::one_line(&first.title, 60),
            first.id
        ));
    }
    if bucket("review") > 0 || bucket("now") > 3 || view["goals"].as_array()?.len() > 15 {
        line.push_str("\nReview: harness gc --tasks --all --dry-run");
    }
    Some(line)
}

pub(crate) fn duplicate(root: &std::path::Path, title: &str, goal: &str) -> Option<String> {
    let index = util::read_json(&paths::tasks_dir().join("index.json")).ok()??;
    for (id, row) in index.as_object()? {
        if row["title"] != title || row["root"].as_str() != root.to_str() {
            continue;
        }
        if let Ok(t) = tasks::load(id) {
            if t.archived_into.is_empty()
                && tasks::OPEN_STATES.contains(&t.state.as_str())
                && t.title == title
                && t.goal == goal
                && std::path::Path::new(&t.root) == root
            {
                return Some(id.clone());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn goals_cover_review_and_backlog_once_and_never_mix_projects() {
        let pool: Pool = [
            "T-a-20260101-work",
            "T-a-20260101-check",
            "T-b-20260101-other",
            "T-b-20260101-now",
        ]
        .into_iter()
        .map(|id| {
            (
                id.to_owned(),
                Task {
                    id: id.into(),
                    ..Default::default()
                },
            )
        })
        .collect();
        let buckets = json!({"backlog":["T-a-20260101-work","T-b-20260101-other"],"review":["T-a-20260101-check"],"now":["T-b-20260101-now"]});
        let bad = (
            vec!["T-a-20260101-work".into(), "T-b-20260101-other".into()],
            vec!["wrong".into()],
        );
        let good = (
            vec!["T-a-20260101-work".into(), "T-a-20260101-check".into()],
            vec!["a review done+integrated｜ship".into()],
        );
        let goals = management(&pool, &buckets, &[bad, good.clone(), good]);
        assert_eq!(goals.as_array().unwrap().len(), 2);
        assert_eq!(goals[0]["goal"], "ship");
        assert_eq!(goals[0]["next_task"], "T-a-20260101-check");
        assert_eq!(
            goals[0]["tasks"],
            json!(["T-a-20260101-check", "T-a-20260101-work"])
        );
        assert_eq!(goals[0]["review_count"], 1);
        assert_eq!(goals[1]["tasks"], json!(["T-b-20260101-other"]));
        assert_eq!(goals[1]["goal"], "待分配目标");
    }
    #[test]
    fn no_quota_can_drop_work() {
        let pool: Pool = (0..30)
            .map(|n| {
                let id = format!("T-demo-20230101-{n}");
                (
                    id.clone(),
                    Task {
                        id,
                        state: "active".into(),
                        ..Default::default()
                    },
                )
            })
            .collect();
        let groups = pool
            .keys()
            .map(|id| (vec![id.clone()], vec![]))
            .collect::<Vec<_>>();
        let view = dashboard(&pool, &groups);
        assert_eq!(view["buckets"]["now"].as_array().unwrap().len(), 3);
        assert_eq!(view["buckets"]["next"].as_array().unwrap().len(), 7);
        assert_eq!(view["goals"].as_array().unwrap().len(), 20);
    }
    #[test]
    fn no_inference_from_a_pr_number_alone() {
        let mut t = Task {
            id: "T-demo-20230101-ci".into(),
            state: "queued".into(),
            branch: "fix".into(),
            title: "Watch CI on PR #7 (fix @abc) until checks conclude".into(),
            ..Default::default()
        };
        let receipts = BTreeMap::from([("demo#7@fix".into(), "sha".into())]);
        assert!(reason(&t, &receipts).is_some());
        t.dod.push(tasks::Item {
            status: "open".into(),
            text: "report CI to coordinator".into(),
            ..Default::default()
        });
        assert!(reason(&t, &receipts).is_none());
        t.dod.clear();
        t.branch = "different".into();
        assert!(reason(&t, &receipts).is_none());
        t.branch = "fix".into();
        t.title.push_str(" and deploy");
        assert!(reason(&t, &receipts).is_none());
    }
}
