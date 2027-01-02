mod policy;
pub(crate) mod program;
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

pub(crate) type Receipts = BTreeMap<String, (String, util::Moment)>;

fn in_window(t: &Task, at: util::Moment) -> bool {
    util::parse_iso(&t.created).is_ok_and(|start| at >= start)
}

type Pool = BTreeMap<String, Task>;
// A request to run a check, or one any reviewer can satisfy, is not a
// personal decision. Ambiguous requests stay visible for verification.
fn choice(text: &str) -> bool {
    let text = text.to_lowercase();
    [
        "approve",
        "approval",
        "choose",
        "decision",
        "decide",
        "whether",
        "accept the",
        "authorize",
        "adopt or",
        "同意",
        "决定",
        "认可",
        "确认",
        "是否",
        "取舍",
        "批准",
        "回绝",
        "选择",
        "授权",
    ]
    .iter()
    .any(|v| text.contains(v))
}

// These are alternatives the agent can try without exercising the owner's
// authority. Keep the request open as a risk until a reviewer actually answers.
fn independent_path(ask: &str, block: &str) -> bool {
    let text = format!("{ask} {block}").to_lowercase();
    [
        "用户或另一个会话",
        "用户或独立审阅",
        "a quiet machine for the full gate, or maintainer decision",
        "another session can confirm",
    ]
    .iter()
    .any(|term| text.contains(term))
}

fn timeline(t: &Task) -> Vec<Value> {
    t.history
        .iter()
        .filter_map(|h| {
            let date = h.what.strip_prefix("deadline set to ")?;
            util::parse_iso(date).ok()?;
            Some(json!({"recorded":h.at,"deadline":date}))
        })
        .collect()
}

// A branch name alone is just a lead. Require every signed revision to
// belong to the merged head and never infer that a deployment succeeded.
fn overdue_review(t: &Task, flags: &Value, receipts: &Receipts, cwd: &std::path::Path) -> Value {
    let open: Vec<_> = t
        .dod
        .iter()
        .filter(|d| d.status == "open")
        .map(|d| &d.id)
        .collect();
    let heads: BTreeSet<_> = t
        .dod
        .iter()
        .filter(|d| d.status == "attested")
        .map(|d| d.head.as_deref().unwrap_or(""))
        .collect();
    let mut leads = Vec::new();
    let mut verified = Vec::new();
    if !matches!(t.branch.as_str(), "" | "main" | "master" | "HEAD") {
        let prefix = format!("{}#", project(t));
        let suffix = format!("@{}", t.branch);
        for (key, (sha, at)) in receipts
            .iter()
            .filter(|(k, _)| k.starts_with(&prefix) && k.ends_with(&suffix))
        {
            leads.push(key);
            if in_window(t, *at)
                && !heads.is_empty()
                && heads.iter().all(|head| {
                    matches!(head.len(), 12 | 40 | 64)
                        && head.bytes().all(|c| c.is_ascii_hexdigit())
                        && util::git_ask(
                            cwd,
                            &["merge-base", "--is-ancestor", head, &format!("{sha}^2")],
                        )
                        .0 == 0
                })
            {
                verified.push(json!({"pr":key,"merge":sha}));
            }
        }
    }
    let next = if !flags["decision"].is_null() {
        "owner"
    } else if t.state == "blocked" || t.blocked.is_some() {
        "verify_blocker"
    } else if !open.is_empty() {
        "finish_acceptance"
    } else if verified.is_empty() {
        "verify_delivery"
    } else {
        "review_closeout"
    };
    json!({"created":t.created,"deadline":t.deadline,"deadline_history":timeline(t),
        "branch_candidates":leads,"verified_revisions":verified,"open_criteria":open,"next":next})
}

// Group only requests to publish the same branch when one attested commit
// contains the other. Every source record and approval remains independent.
fn publication(t: &Task) -> Option<&str> {
    let b = t.blocked.as_ref()?;
    let request = b.need.to_lowercase();
    if matches!(t.branch.as_str(), "" | "HEAD" | "main" | "master")
        || !(request.contains("pull request") || request.contains("开 pr"))
    {
        return None;
    }
    let head = t.dod.first()?.head.as_deref()?;
    (matches!(head.len(), 12 | 40 | 64)
        && head.bytes().all(|c| c.is_ascii_hexdigit())
        && t.dod
            .iter()
            .all(|d| d.status == "attested" && d.head.as_deref() == Some(head)))
    .then_some(head)
}

fn owner_actions(pool: &Pool, alerts: &Value) -> Vec<Vec<String>> {
    let mut actions: Vec<Vec<String>> = vec![];
    for t in pool
        .values()
        .filter(|t| !alerts[&t.id]["decision"].is_null())
    {
        if let Some(head) = publication(t) {
            if let Some(group) = actions.iter_mut().find(|g| {
                g.iter().all(|id| {
                    let other = &pool[id];
                    if other.branch != t.branch || project(other) != project(t) {
                        return false;
                    }
                    let Some(rev) = publication(other) else {
                        return false;
                    };
                    let Ok(cwd) = std::env::current_dir() else {
                        return false;
                    };
                    util::git_ask(&cwd, &["merge-base", "--is-ancestor", head, rev]).0 == 0
                        || util::git_ask(&cwd, &["merge-base", "--is-ancestor", rev, head]).0 == 0
                })
            }) {
                group.push(t.id.clone());
                continue;
            }
        }
        actions.push(vec![t.id.clone()]);
    }
    actions
}

pub(crate) fn reconcile(pool: &Pool, view: &mut Value) -> util::Result<()> {
    let cwd = std::env::current_dir()?;
    let receipts = merges();
    let mut overdue = json!({});
    for (id, t) in pool {
        let flags = &view["signals"][id];
        if flags["risk"]["reasons"]
            .as_array()
            .is_some_and(|r| r.iter().any(|k| k == "overdue"))
        {
            overdue[id] = overdue_review(t, flags, &receipts, &cwd);
        }
    }
    view["overdue"] = overdue;
    Ok(())
}

// The runtime only suggests a next check. A failed, partial or fabricated
// answer never changes membership, the local findings or who must decide.
pub(crate) fn advise(view: &mut Value, runtime: Option<&str>) {
    let mut rows = Vec::new();
    for (id, x) in view["overdue"].as_object().into_iter().flatten() {
        let count = |key: &str| x[key].as_array().map_or(0, Vec::len);
        let day = |key: &str| {
            x[key]
                .as_str()
                .unwrap_or_default()
                .chars()
                .take(10)
                .collect::<String>()
        };
        let title = format!(
            "{} {} changes={} matched={} open={} next={} {}",
            day("created"),
            day("deadline"),
            count("deadline_history"),
            count("verified_revisions"),
            count("open_criteria"),
            x["next"].as_str().unwrap_or_default(),
            util::one_line(view["titles"][id].as_str().unwrap_or_default(), 65)
        );
        rows.push(json!({"overdue":true,"id":id,"title":title}));
    }
    let total = rows.len();
    let (mode, groups, notes) = gc_runtime::suggest(runtime, &Value::Array(rows));
    let mut reviewed = 0;
    for (ids, note) in groups.into_iter().zip(notes) {
        if matches!(
            note.as_str(),
            "verify_delivery" | "finish_checks" | "clarify_owner" | "follow_up"
        ) {
            for id in ids {
                view["overdue"][&id]["suggested_check"] = json!(note);
                reviewed += 1;
            }
        }
    }
    view["overdue_review"] = json!({"runtime":mode,"reviewed":reviewed,"total":total});
}

fn decisions(pool: &Pool) -> util::Result<BTreeMap<String, Vec<String>>> {
    let mut pending: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let ledger = util::read_json(&paths::auth_state())?.unwrap_or_default();
    let alias = std::env::var("HARNESS_GOAL_OWNER")
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let reference = regex::Regex::new(r"R-[0-9]{8}-[a-zA-Z0-9]+").expect("approval ID");
    if !ledger.is_null() {
        if let Some(reqs) = ledger["requests"].as_object() {
            for (id, r) in reqs {
                if matches!(
                    r["state"].as_str(),
                    Some("pending" | "unconfirmed" | "needs-plan")
                ) {
                    if let Some(k) = r["task"].as_str().filter(|k| pool.contains_key(*k)) {
                        let tag = if r["state"] == "pending" {
                            "decision"
                        } else {
                            "check"
                        };
                        pending
                            .entry(k.into())
                            .or_default()
                            .push(format!("{tag} {id}"));
                    }
                }
            }
        }
    }
    let mut merged = None;
    let pr = regex::Regex::new(r"(?i)merge PR #([0-9]+)\b").expect("PR");
    for t in pool.values() {
        for ask in crate::asks::open(&t.id)? {
            let who = ask.who.to_lowercase();
            let stale = reference
                .find_iter(&ask.what)
                .any(|r| ledger["requests"][r.as_str()]["state"] != "pending");
            let human = (!alias.is_empty() && who.trim_start_matches('@') == alias)
                || ["human", "owner", "用户", "本人", "所有者", "maintainer"]
                    .iter()
                    .any(|s| who.contains(s));
            let delivered = pr.captures(&ask.what).is_some_and(|m| {
                let prefix = format!("{}#{}@", project(t), &m[1]);
                merged
                    .get_or_insert_with(merges)
                    .keys()
                    .any(|k| k.starts_with(&prefix))
            });
            let alternative = independent_path(
                &ask.what,
                t.blocked.as_ref().map_or("", |b| b.reason.as_str()),
            );
            let tag = if alternative
                || stale
                || terminal(t)
                || ask.status != crate::asks::ASKED
                || delivered
            {
                "check"
            } else if human
                && [
                    "请你验收",
                    "本人验收",
                    "请验收",
                    "确认验收",
                    "请您验收",
                    "请你签收",
                    "your sign-off",
                    "please sign off",
                    "your acceptance",
                ]
                .iter()
                .any(|term| ask.what.to_lowercase().contains(term))
            {
                "acceptance"
            } else if human && (choice(&ask.what) || pr.is_match(&ask.what)) {
                "decision"
            } else if human || crate::asks::is_overdue(&ask, util::now()) {
                "check"
            } else {
                "waiting"
            };
            pending
                .entry(t.id.clone())
                .or_default()
                .push(format!("{tag} {}", ask.id));
        }
    }
    Ok(pending)
}

pub(crate) fn protected(pool: &Pool) -> util::Result<BTreeSet<String>> {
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
    ids.extend(decisions(pool)?.into_keys());
    Ok(ids)
}

// Only count a local merge receipt for the current project and matching branch.
// A closed issue, a missing checkout or a semantic match cannot settle open work.
pub(crate) fn merges() -> Receipts {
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
            "--format=%H %cI %s",
            "origin/main",
            "--",
        ],
    );
    if status == 0 {
        for line in lines.lines() {
            let Some((meta, rest)) = line.split_once(" Merge pull request #") else {
                continue;
            };
            let Some((sha, date)) = meta.split_once(' ') else {
                continue;
            };
            let Ok(at) = util::parse_iso(date) else {
                continue;
            };
            let Some((pr, source)) = rest.split_once(" from ") else {
                continue;
            };
            let Some((_, branch)) = source.split_once('/') else {
                continue;
            };
            receipts.insert(format!("{project}#{pr}@{branch}"), (sha.to_string(), at));
        }
    }
    receipts
}
// Only a branch delivered into this project's mainline can supersede an
// attested task. Reject abbreviated IDs that are not unambiguously commits.
fn delivered(t: &Task, receipts: &Receipts) -> Option<String> {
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
    for (key, (sha, at)) in receipts {
        if !key.starts_with(&prefix) || !key.ends_with(&suffix) {
            continue;
        }
        if in_window(t, *at)
            && heads.iter().all(|head| {
                util::git_ask(
                    &cwd,
                    &["merge-base", "--is-ancestor", head, &format!("{sha}^2")],
                )
                .0 == 0
            })
        {
            return Some(format!(
                "attested work merged as {key} at {sha}; original verdict unchanged"
            ));
        }
    }
    None
}

pub(crate) fn reason(t: &Task, receipts: &Receipts) -> Option<String> {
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
        .filter(|(_, at)| in_window(t, *at))
        .map(|(sha, _)| {
            format!("superseded by merged PR {key} at {sha}; original verdict unchanged")
        })
}

// The management view is built only after archive decisions. It cannot
// discharge a review, change a task state or authorize a deletion.
pub(crate) fn organize(
    pool: &Pool,
    view: &mut Value,
    runtime: Option<&str>,
) -> util::Result<String> {
    let mut rows = vec![];
    for bucket in ["review", "backlog", "now", "next", "waiting", "dormant"] {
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
    if let Some(saved) = util::read_json(&review_path())? {
        let retained: Pool = rows
            .iter()
            .filter_map(|row| {
                let id = row["id"].as_str()?;
                Some((id.to_owned(), pool.get(id)?.clone()))
            })
            .collect();
        let mut next = refreshed(&retained, &saved);
        if next["goals"]
            .as_array()
            .is_some_and(|gs| gs.iter().any(|g| g["goal"] != UNASSIGNED))
        {
            next["goal_source"] = json!("saved");
            learn_rules(&retained, &mut next, runtime);
            review_pending(&retained, &mut next, runtime);
            evolve(&retained, &saved, &mut next, runtime);
            *view = next;
            return Ok("saved".into());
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
        learn_rules(pool, view, runtime);
    }
    view["goal_source"] = json!(mode);
    Ok(mode)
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
    for key in ["now", "next", "waiting", "dormant"] {
        pending.extend(ids(key));
    }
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
                        .flat_map(|s| s.split(['+', '/']))
                        .all(|part| {
                            matches!(
                                part,
                                "review"
                                    | "now"
                                    | "next"
                                    | "waiting"
                                    | "dormant"
                                    | "blocked"
                                    | "paused"
                                    | ""
                                    | "·"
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

// Project-local anchors only. Common checkout branches and generic words are not identities.
fn anchors(t: &Task) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    if !matches!(
        t.branch.trim(),
        "" | "HEAD" | "main" | "master" | "develop" | "trunk"
    ) {
        keys.insert(format!("branch:{}", t.branch.trim()));
    }
    for (kind, text) in [("title", &t.title), ("goal", &t.goal)] {
        let text = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if text.chars().count() >= 12 {
            keys.insert(format!("{kind}:{text}"));
        }
    }
    let prefix = t.title.split_whitespace().take(4).collect::<Vec<_>>();
    if prefix.len() == 4 {
        keys.insert(format!("prefix:{}", prefix.join(" ").to_lowercase()));
    }
    for part in t.title.split('#').skip(1) {
        let id: String = part.chars().take_while(char::is_ascii_digit).collect();
        if !id.is_empty() {
            keys.insert(format!("issue:{id}"));
        }
    }
    keys
}

// Keep the membership stable across priority changes. A new child follows its
// parent, never a task in another project. Unrelated arrivals stay visible.
fn refreshed(pool: &Pool, saved: &Value) -> Value {
    let mut groups = Vec::new();
    let mut assigned = BTreeMap::new();
    let mut profiles = vec![];
    for g in saved["goals"].as_array().into_iter().flatten() {
        if g["goal"]
            .as_str()
            .is_none_or(|s| s.trim().is_empty() || s == "待分配目标")
        {
            continue;
        }
        profiles.push(g);
        let mut members = Vec::new();
        for k in g["tasks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if pool.contains_key(k) && !assigned.contains_key(k) {
                assigned.insert(k.to_owned(), groups.len());
                members.push(k.to_owned());
            }
        }
        groups.push((
            members,
            vec![g["goal"].as_str().unwrap_or("待分配目标").to_owned()],
        ));
    }
    let mut unverified: BTreeSet<String> = saved["unverified"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| pool.contains_key(*id))
        .map(str::to_owned)
        .collect();
    let mut decisions = json!({});
    let learned = program::load(saved, &profiles);
    let mut learned_hits = json!({});
    let retrieval = program::Index::fit(pool, saved, &profiles);
    let router = if pool.len() > assigned.len() {
        policy::Router::fit(pool, &profiles, &assigned, &unverified)
    } else {
        policy::Router::default()
    };
    // Only saved members vote. A guess must not seed more guesses in this pass.
    let mut index: BTreeMap<(&str, String), Vec<usize>> = BTreeMap::new();
    for (id, n) in &assigned {
        if unverified.contains(id) {
            continue;
        }
        let t = &pool[id];
        for key in anchors(t) {
            index.entry((project(t), key)).or_default().push(*n);
        }
    }
    let originals = groups.clone();
    loop {
        let before = assigned.len();
        for (id, t) in pool {
            if assigned.contains_key(id) {
                continue;
            }
            if let Some(parent) = t
                .parent
                .as_ref()
                .filter(|p| assigned.contains_key(*p) && project(&pool[*p]) == project(t))
            {
                let index = assigned[parent];
                groups[index].0.push(id.clone());
                assigned.insert(id.clone(), index);
            } else if t.parent.is_none() {
                let hits: BTreeSet<usize> = anchors(t)
                    .into_iter()
                    .filter_map(|key| {
                        let branch = key.starts_with("branch:");
                        let weak = branch || key.starts_with("prefix:");
                        let votes = index.get(&(project(t), key))?;
                        // A shared checkout alone frequently links unrelated work.
                        if branch {
                            let words = |title: &str| {
                                title
                                    .split(|c: char| !c.is_alphanumeric())
                                    .filter(|w| w.chars().count() >= 5)
                                    .map(str::to_lowercase)
                                    .collect::<BTreeSet<_>>()
                            };
                            let incoming = words(&t.title);
                            if !votes.iter().any(|n| {
                                originals[*n].0.iter().any(|id| {
                                    !unverified.contains(id)
                                        && pool[id].branch == t.branch
                                        && !incoming.is_disjoint(&words(&pool[id].title))
                                })
                            }) {
                                return None;
                            }
                        }
                        (!weak || votes.len() >= 2).then_some(votes)
                    })
                    .flatten()
                    .copied()
                    .collect();
                if let Some(n) = match hits.len() {
                    1 => hits.first().copied(),
                    0 => classify(t, &profiles)
                        .or_else(|| {
                            let (n, trace) = router.predict(t, &profiles)?;
                            decisions[id] = trace;
                            Some(n)
                        })
                        .or_else(|| {
                            let (n, lines) = learned.as_ref()?.predict(t, &profiles)?;
                            if saved["corrections"][id] == profiles[n]["goal"] {
                                return None;
                            }
                            learned_hits[id] = json!({"goal":profiles[n]["goal"],"lines":lines});
                            Some(n)
                        })
                        .or_else(|| {
                            let (n, trace) = retrieval.as_ref()?.predict(t, &profiles)?;
                            if saved["corrections"][id] == profiles[n]["goal"] {
                                return None;
                            }
                            learned_hits[id] = trace;
                            Some(n)
                        }),
                    _ => None,
                } {
                    groups[n].0.push(id.clone());
                    assigned.insert(id.clone(), n);
                }
            }
        }
        if before == assigned.len() {
            break;
        }
    }
    let mut board = dashboard(pool, &groups);
    for g in board["goals"].as_array_mut().unwrap() {
        if let Some(id) = g["tasks"][0].as_str() {
            if let Some(n) = assigned.get(id) {
                if profiles[*n]["rules"].is_array() {
                    g["rules"] = profiles[*n]["rules"].clone();
                }
            }
        }
    }
    for id in assigned.keys() {
        if !originals.iter().any(|g| g.0.contains(id)) {
            unverified.insert(id.clone());
        }
    }
    if saved["corrections"].is_object() {
        board["corrections"] = saved["corrections"].clone();
    }
    if saved["goal_search"].is_object() {
        board["goal_search"] = saved["goal_search"].clone();
    }
    if saved["goal_program"].is_object() {
        board["goal_program"] = saved["goal_program"].clone();
        board["program_decisions"] = learned_hits;
    }
    board["routing_policy"] = json!({"projects":router.audit,"decisions":decisions});
    board["unverified"] = json!(unverified);
    board
}

fn signals(t: &Task, pending: Option<&Vec<String>>, now: util::Moment) -> Value {
    let mut flags = json!({});
    let mut risks = Vec::new();
    if let Some(ids) = pending {
        let personal: Vec<_> = ids.iter().filter(|x| x.starts_with("decision ")).collect();
        if !personal.is_empty() {
            flags["decision"] = json!(personal);
        }
        if ids.iter().any(|x| x.starts_with("check ")) {
            risks.push("unresolved record");
        }
    }
    if terminal(t) {
        // Only records that could not be archived are passed to this view.
        flags["acceptance"] = json!(t.state);
    } else {
        if t.state == "blocked" || t.blocked.is_some() {
            risks.push("blocked");
        }
        if let Some(block) = &t.blocked {
            let need = block.need.to_lowercase();
            if pending.is_none()
                && ["批准", "决定", "确认", "approve", "decision"]
                    .iter()
                    .any(|s| need.contains(s))
                && !need.contains("到期后")
            {
                flags["decision"] = json!([format!("block {}", block.since)]);
            }
        }
        if t.state == "stalled" {
            risks.push("stalled");
        }
        if t.urgent == Some(true) {
            risks.push("urgent");
        }
        if t.deadline
            .as_deref()
            .is_some_and(|d| util::parse_iso(d).is_ok_and(|at| at <= now))
        {
            risks.push("overdue");
        }
        if t.dod.iter().any(|d| {
            d.status == "waived" && util::parse_iso(&d.waived_until).is_ok_and(|at| at <= now)
        }) {
            risks.push("waiver expired");
        } else if !t.dod.is_empty()
            && t.dod
                .iter()
                .all(|d| matches!(d.status.as_str(), "attested" | "waived"))
        {
            flags["acceptance"] = json!(t.dod.iter().map(|d| (&d.id, &d.at)).collect::<Vec<_>>());
        }
    }
    if !risks.is_empty() {
        flags["risk"] = json!({"reasons":risks,"pending":pending,"deadline":t.deadline,"since":t.blocked.as_ref().map(|b|&b.since)});
    }
    flags
}

// A workflow signal is not necessarily an interruption. Keep the full
// record for automated follow-up, including when a notification is quiet.
fn personal(t: &Task, flags: &Value, pending: Option<&Vec<String>>, now: util::Moment) -> Value {
    let mut out = json!({});
    if !flags["decision"].is_null() {
        out["decision"] = flags["decision"].clone();
    }
    if terminal(t) {
        return out;
    }
    if let Some(items) = pending {
        let requests: Vec<_> = items
            .iter()
            .filter(|s| s.starts_with("acceptance "))
            .collect();
        if !requests.is_empty() {
            out["acceptance"] = json!(requests);
        }
    }
    let mut reasons = Vec::new();
    if t.urgent == Some(true) {
        reasons.push("urgent");
    }
    if matches!(t.severity.as_str(), "incident" | "exposure")
        && !t.severity_evidence.trim().is_empty()
    {
        reasons.push(t.severity.as_str());
    }
    if util::parse_iso(&t.critical_at).is_ok_and(|at| at <= now) {
        reasons.push("critical window");
    }
    if flags["risk"]["reasons"]
        .as_array()
        .is_some_and(|r| r.iter().any(|v| v == "waiver expired"))
    {
        reasons.push("waiver expired");
    }
    if !reasons.is_empty() {
        out["risk"] = json!({"reasons": reasons, "critical_at": t.critical_at, "evidence": t.severity_evidence, "urgent_reason":t.why_urgent});
    }
    out
}

pub(crate) fn watch(pool: &Pool, view: &mut Value) -> util::Result<()> {
    let pending = decisions(pool)?;
    let now = util::now();
    let mut events = json!({});
    let mut records = json!({});
    let mut titles = json!({});
    for g in view["goals"].as_array_mut().into_iter().flatten() {
        let mut ids = Vec::new();
        for id in g["tasks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let t = &pool[id];
            titles[id] = json!(util::one_line(&t.title, 100));
            let flags = signals(t, pending.get(id), now);
            if flags != json!({}) {
                records[id] = flags.clone();
            }
            let flags = personal(t, &flags, pending.get(id), now);
            if flags != json!({}) {
                ids.push(id.to_owned());
                events[id] = flags;
            }
        }
        g["attention"] = json!(ids);
    }
    view["titles"] = titles;
    view["owner_actions"] = json!(owner_actions(pool, &events));
    view["signals"] = records;
    view["alerts"] = events;
    Ok(())
}

pub(crate) fn board() -> util::Result<Value> {
    let saved = util::read_json(&review_path())?.unwrap_or_default();
    let pool: Pool = tasks::all_tasks()?
        .into_iter()
        .map(|t| (t.id.clone(), t))
        .collect();
    let mut view = refreshed(&pool, &saved);
    watch(&pool, &mut view)?;
    reconcile(&pool, &mut view)?;
    Ok(view)
}

pub(crate) fn display(view: &Value, previous: Option<&Value>) -> String {
    let mut lines = vec![];
    if previous.is_none() {
        if let Some(actions) = view["owner_actions"].as_array() {
            lines.push(format!(
                "Owner decisions: {} · overdue records: {}",
                actions.len(),
                view["overdue"].as_object().map_or(0, serde_json::Map::len)
            ));
            for ids in actions.iter().filter_map(Value::as_array) {
                let members = ids.iter().filter_map(Value::as_str).collect::<Vec<_>>();
                if let Some(first) = members.first() {
                    lines.push(format!(
                        "  {} ({})",
                        view["titles"][*first].as_str().unwrap_or(""),
                        members.join(", ")
                    ));
                }
            }
        }
    }
    let mut seen_decisions = BTreeSet::new();
    for goal in view["goals"].as_array().into_iter().flatten() {
        let mut counts = [0; 3];
        let mut first = None;
        for id in goal["attention"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let flags = &view["alerts"][id];
            for (index, key) in ["decision", "risk", "acceptance"].iter().enumerate() {
                if !flags[*key].is_null() && previous.is_none_or(|old| old[id][*key] != flags[*key])
                {
                    if index == 0 {
                        let representative = view["owner_actions"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_array)
                            .find(|g| g.iter().any(|v| v == id))
                            .and_then(|g| g.first())
                            .and_then(Value::as_str)
                            .unwrap_or(id);
                        if !seen_decisions.insert(representative) {
                            continue;
                        }
                    }
                    counts[index] += 1;
                    if first.is_none() || index == 0 {
                        first = Some(id);
                    }
                }
            }
        }
        if previous.is_some() && first.is_none() {
            continue;
        }
        let key = first
            .or_else(|| goal["next_task"].as_str())
            .unwrap_or_default();
        lines.push(format!(
            "{} · {} ({} tasks) · {} decision / {} risk / {} acceptance · {} ({})",
            goal["project"].as_str().unwrap_or_default(),
            util::one_line(goal["goal"].as_str().unwrap_or_default(), 80),
            goal["tasks"].as_array().map_or(0, Vec::len),
            counts[0],
            counts[1],
            counts[2],
            view["titles"][key].as_str().unwrap_or_default(),
            key
        ));
    }
    lines.join("\n")
}

fn changes() -> util::Result<Option<String>> {
    let pool: Pool = tasks::all_tasks()?
        .into_iter()
        .map(|t| (t.id.clone(), t))
        .collect();
    let saved = util::read_json(&review_path())?.unwrap_or_default();
    let mut view = refreshed(&pool, &saved);
    watch(&pool, &mut view)?;
    let mut text = String::new();
    util::update_json(
        &paths::home().join("portfolio-alerts.json"),
        json!({}),
        util::PRIVATE_MODE,
        |old| {
            text = display(&view, Some(old));
            *old = view["alerts"].clone();
            Ok(())
        },
    )?;
    Ok((!text.is_empty()).then(|| format!("Goals · harness board --goals\n{text}")))
}

pub(crate) fn brief() -> Option<String> {
    if !review_path().exists() {
        return None;
    }
    changes()
        .unwrap_or_else(|_| Some("Goal review unavailable. Check harness board --goals.".into()))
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
        assert_eq!(
            goals[1]["tasks"],
            json!(["T-b-20260101-now", "T-b-20260101-other"])
        );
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
        assert_eq!(view["goals"].as_array().unwrap().len(), 30);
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
        let receipts = BTreeMap::from([(
            "demo#7@fix".into(),
            (
                "sha".into(),
                util::parse_iso("2026-12-21T10:00:00Z").unwrap(),
            ),
        )]);
        t.created = "2026-12-22T01:00:00Z".into();
        assert!(reason(&t, &receipts).is_none());
        t.created = "2026-12-21T08:00:00Z".into();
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

    #[test]
    fn distinguish_choice_from_work() {
        assert!(choice(
            "review PR #34 and decide whether to enable the candidate"
        ));
        assert!(choice("确认这次验收是否通过"));
        assert!(!choice("Wait for GitHub Actions run 120"));
        assert!(!choice("A separate agent or human signs the review"));
    }
    #[test]
    fn only_personal_events_interrupt() {
        let now = util::parse_iso("2027-01-01T12:00:00Z").unwrap();
        let mut t = Task {
            state: "blocked".into(),
            deadline: Some("2027-01-01T11:00:00Z".into()),
            ..Default::default()
        };
        let raw = signals(&t, None, now);
        assert!(raw["risk"].is_object());
        assert_eq!(personal(&t, &raw, None, now), json!({}));
        assert_eq!(
            personal(&t, &raw, Some(&vec!["acceptance Q-1".into()]), now)["acceptance"],
            json!(["acceptance Q-1"])
        );
        t.severity = "incident".into();
        t.severity_evidence = "outage".into();
        assert!(personal(&t, &raw, None, now)["risk"].is_object());
        t.state = "done".into();
        assert_eq!(personal(&t, &signals(&t, None, now), None, now), json!({}));
    }
    #[test]
    fn quiet_until_an_event_and_rearm_after_resolution() {
        let now = util::parse_iso("2027-01-01T12:00:00Z").unwrap();
        let mut task = Task {
            id: "T-a-20261201-1".into(),
            state: "active".into(),
            deadline: Some("2027-01-02T00:00:00Z".into()),
            ..Default::default()
        };
        assert_eq!(signals(&task, None, now), json!({}));
        task.deadline = Some("2027-01-01T12:00:00Z".into());
        let flags = signals(&task, Some(&vec!["decision Q-1".into()]), now);
        assert!(flags["decision"].is_array() && flags["risk"].is_object());
        let mut view =
            json!({"goals":[{"goal":"ship","tasks":["a"],"attention":["a"]}],"alerts":{"a":flags}});
        assert!(!display(&view, Some(&json!({}))).is_empty());
        assert!(display(&view, Some(&view["alerts"])).is_empty());
        let old = view["alerts"].clone();
        view["alerts"]["a"]["acceptance"] = json!("done");
        assert!(display(&view, Some(&old)).contains("1 acceptance"));
        assert!(!display(&view, Some(&json!({}))).is_empty());
        task.state = "done".into();
        assert_eq!(signals(&task, None, now), json!({"acceptance":"done"}));
    }

    #[test]
    fn offline_refresh_reuses_saved_goals_and_rechecks_the_unassigned() {
        let _home = crate::testutil::Home::new("saved-goals-");
        let mut pool = Pool::new();
        for (name, title, branch) in [
            ("a", "fix #45", "release"),
            ("b", "ship #28", "next"),
            ("new", "review #45", "main"),
            ("unclear", "review #45 and #28", "next"),
            ("other", "new", "main"),
        ] {
            let id = format!("T-app-20260101-{name}");
            pool.insert(
                id.clone(),
                Task {
                    id,
                    title: title.into(),
                    branch: branch.into(),
                    state: "active".into(),
                    ..Default::default()
                },
            );
        }
        let saved = json!({"goals":[{"goal":"first","tasks":["T-app-20260101-a"]},{"goal":"second","tasks":["T-app-20260101-b"]},{"goal":"待分配目标","tasks":["T-app-20260101-new"]}]});
        util::write_json(&review_path(), &saved, util::DEFAULT_MODE).unwrap();
        let mut view = dashboard(&pool, &[]);
        organize(&pool, &mut view, Some("none")).unwrap();
        assert_eq!(view["goal_source"], "saved");
        assert_eq!(
            view["goals"][0]["tasks"],
            json!(["T-app-20260101-a", "T-app-20260101-new"])
        );
        assert_eq!(view["goals"][2]["tasks"].as_array().unwrap().len(), 2);
        assert_eq!(view["goals"], refreshed(&pool, &view)["goals"]);
        assert_eq!(util::read_json(&review_path()).unwrap().unwrap(), saved);
    }
    #[test]
    fn a_new_child_follows_only_its_own_project_and_keeps_its_alert() {
        let a = "T-a-20260101-parent";
        let saved = json!({"goals":[{"goal":"ship","tasks":[a]}]});
        let mut pool = Pool::new();
        for id in [a, "T-a-20260101-child", "T-b-20260101-other"] {
            pool.insert(
                id.into(),
                Task {
                    id: id.into(),
                    state: "blocked".into(),
                    parent: (id != a).then(|| a.into()),
                    ..Default::default()
                },
            );
        }
        let v = refreshed(&pool, &saved);
        assert_eq!(v["goals"][0]["tasks"], json!([a, "T-a-20260101-child"]));
        assert_eq!(v["goals"][1]["project"], "b");
        assert_eq!(v["buckets"]["waiting"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn outstanding_question_holds_completed_work_out_of_archives() {
        let _home = crate::testutil::Home::new("watch-");
        let id = "T-a-20270101-stop";
        let path = tasks::task_dir(id).join("asks.json");
        let pool = Pool::from([(
            id.into(),
            Task {
                id: id.into(),
                state: "done".into(),
                ..Default::default()
            },
        )]);
        for status in ["asked", "draft", "answered", "withdrawn"] {
            util::write_json(
                &path,
                &json!({"asks":[{"id":"Q1","who":"owner","status":status}]}),
                util::PRIVATE_MODE,
            )
            .unwrap();
            assert_eq!(
                protected(&pool).unwrap().contains(id),
                matches!(status, "asked" | "draft")
            );
        }
    }

    #[test]
    fn evidence_and_independent_review_are_not_user_approvals() {
        assert!(independent_path("确认验收", "只有用户或另一个会话能确认"));
        assert!(!independent_path("确认验收", "只有用户能确认"));
        let t = Task {
            id: "T-demo-20260101-a".into(),
            branch: "topic".into(),
            state: "active".into(),
            ..Default::default()
        };
        let receipts = BTreeMap::from([("demo#7@topic".into(), ("abcd".into(), util::now()))]);
        let report = overdue_review(&t, &json!({}), &receipts, std::path::Path::new("."));
        assert_eq!(report["verified_revisions"], json!([]));
        assert_eq!(report["branch_candidates"].as_array().unwrap().len(), 1);
        assert_eq!(report["next"], "verify_delivery");
        assert_eq!(report["deadline_history"], json!([]));
    }
}

fn learn_rules(pool: &Pool, view: &mut Value, runtime: Option<&str>) {
    if runtime == Some("none") {
        return;
    }
    let mut rows = vec![];
    for (n, g) in view["goals"].as_array().into_iter().flatten().enumerate() {
        if g["goal"] == "待分配目标" || g["rules"].is_array() {
            continue;
        }
        let examples = g["tasks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| pool.get(v.as_str()?))
            .take(32)
            .map(|t| util::one_line(&t.title, 90))
            .collect::<Vec<_>>();
        rows.push(json!({"learn":true,"feedback":view["feedback"]==true,"id":n.to_string(),"title":format!("{} {}",g["project"],g["goal"]),"examples":examples}));
    }
    if rows.is_empty() {
        return;
    }
    let (mode, groups, notes) = gc_runtime::suggest(runtime, &json!(rows));
    view["rule_source"] = json!(mode);
    for (ids, note) in groups.into_iter().zip(notes) {
        if ids.len() != 1 {
            continue;
        }
        let Ok(n) = ids[0].parse::<usize>() else {
            continue;
        };
        let terms: BTreeSet<_> = note
            .split('|')
            .map(|s| s.trim().to_lowercase())
            .filter(|s| {
                let t = s.trim_start_matches('!');
                (2..=48).contains(&t.chars().count()) && t.chars().any(char::is_alphabetic)
            })
            .take(64)
            .collect();
        if terms.iter().any(|s| !s.starts_with('!')) {
            view["goals"][n]["rules"] = json!(terms);
        }
    }
}

// Literal terms are data, never regexes or executable instructions.
fn keyword_match(text: &str, term: &str) -> bool {
    if term.is_empty() {
        return false;
    }
    text.match_indices(term).any(|(i, _)| {
        let end = i + term.len();
        let word = |b: u8| b.is_ascii_alphanumeric();
        (!word(term.as_bytes()[0]) || i == 0 || !word(text.as_bytes()[i - 1]))
            && (!word(*term.as_bytes().last().unwrap())
                || end == text.len()
                || !word(text.as_bytes()[end]))
    })
}

fn deliverable(t: &Task) -> String {
    // A prerequisite is not the deliverable. Keep it for agent review only.
    let raw = t
        .title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let title = [" after ", " once ", " provided that ", " subject to "]
        .iter()
        .fold(raw.as_str(), |text, marker| {
            text.split_once(marker).map_or(text, |(head, _)| head)
        });
    title.to_owned()
}

fn classify(t: &Task, profiles: &[&Value]) -> Option<usize> {
    let text = deliverable(t);
    let title = text.as_str();
    let context = format!("{} {}", t.goal, t.branch).to_lowercase();
    let mut scores = Vec::new();
    for (i, g) in profiles.iter().enumerate() {
        if g["project"] != project(t) {
            continue;
        }
        let mut terms = Vec::new();
        let mut veto = false;
        for term in g["rules"]
            .as_array()
            .into_iter()
            .flatten()
            .take(128)
            .filter_map(Value::as_str)
        {
            if term == project(t) {
                continue;
            }
            if let Some(no) = term.strip_prefix('!') {
                if keyword_match(title, no) {
                    veto = true;
                    break;
                }
            } else if term.chars().count() >= 2
                && (keyword_match(title, term) || keyword_match(&context, term))
            {
                terms.push(term);
            }
        }
        if veto {
            continue;
        }
        terms.sort_unstable();
        terms.dedup();
        let mut score = 0;
        let mut command = false;
        for term in &terms {
            if terms
                .iter()
                .any(|other| other.len() > term.len() && other.contains(term))
            {
                continue;
            }
            // A command and its adjacent options identify the surface under
            // discussion. They do not say whether the work is about semantics,
            // speed or reliability. Count them as context, once per candidate.
            if term.starts_with("--") || title.contains(&format!("{term} --")) {
                command = true;
                continue;
            }
            let strong = term.len() >= 7 || term.contains(' ');
            score += if keyword_match(title, term) {
                if strong {
                    4
                } else {
                    2
                }
            } else {
                1
            };
        }
        scores.push((score + usize::from(command), i));
    }
    scores.sort_unstable_by(|a, b| b.cmp(a));
    let &(best, index) = scores.first()?;
    (best >= 4 && best >= scores.get(1).map_or(0, |x| x.0) + 2).then_some(index)
}

const UNASSIGNED: &str = "待分配目标";
fn review_pending(pool: &Pool, view: &mut Value, runtime: Option<&str>) {
    if runtime == Some("none") {
        return;
    }
    let mut rows = vec![];
    let mut catalog = Vec::new();
    for (n, g) in view["goals"].as_array().into_iter().flatten().enumerate() {
        if g["goal"] != UNASSIGNED {
            catalog.push(format!("G{n} {} {}", g["project"], g["goal"]));
            continue;
        }
        for t in g["tasks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|id| pool.get(id.as_str()?))
        {
            if t.parent.as_ref().is_some_and(|id| {
                pool.get(id)
                    .is_some_and(|parent| project(parent) == project(t))
            }) {
                continue;
            }
            rows.push(json!({"route":true,"id":t.id,"title":format!("{} {}",project(t),util::one_line(&t.title,120)),"goal":util::one_line(&t.goal,100)}));
        }
    }
    if catalog.is_empty() || rows.is_empty() {
        return;
    }
    rows[0]["catalog"] = json!(catalog);
    let (mode, groups, notes) = gc_runtime::suggest(runtime, &json!(rows));
    let mut moved = BTreeSet::new();
    for (ids, note) in groups.into_iter().zip(notes) {
        let Some(n) = note.strip_prefix('G').and_then(|v| v.parse::<usize>().ok()) else {
            continue;
        };
        let Some(g) = view["goals"].get_mut(n) else {
            continue;
        };
        if g["goal"] == UNASSIGNED {
            continue;
        }
        for id in ids {
            if g["project"] == project(&pool[&id]) {
                g["tasks"].as_array_mut().unwrap().push(json!(id));
                moved.insert(id);
            }
        }
    }
    // Route a family by its root. Never split unassigned children across model suggestions.
    loop {
        let before = moved.len();
        for (id, t) in pool {
            if moved.contains(id)
                || !view["goals"].as_array().unwrap().iter().any(|g| {
                    g["goal"] == UNASSIGNED
                        && g["tasks"].as_array().unwrap().iter().any(|k| k == id)
                })
            {
                continue;
            }
            if let Some(parent) = t.parent.as_ref().filter(|id| moved.contains(*id)) {
                if let Some(g) = view["goals"].as_array_mut().unwrap().iter_mut().find(|g| {
                    g["project"] == project(t)
                        && g["goal"] != UNASSIGNED
                        && g["tasks"].as_array().unwrap().iter().any(|i| i == parent)
                }) {
                    g["tasks"].as_array_mut().unwrap().push(json!(id));
                    moved.insert(id.clone());
                }
            }
        }
        if moved.len() == before {
            break;
        }
    }
    view["batch_review"] = json!({"runtime":mode,"submitted":rows.len(),"assigned":moved.len()});
    if !moved.is_empty() {
        let mut provisional: BTreeSet<String> = view["unverified"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        provisional.extend(moved.iter().cloned());
        view["unverified"] = json!(provisional);
        // Rebuild derived counts without giving the batch a second vote.
        for g in view["goals"].as_array_mut().unwrap() {
            if g["goal"] == UNASSIGNED {
                g["tasks"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|i| !moved.contains(i.as_str().unwrap()));
            }
            let members = g["tasks"].as_array().unwrap();
            let count = members
                .iter()
                .filter(|id| terminal(&pool[id.as_str().unwrap()]))
                .count();
            let first = members.first().cloned().unwrap_or_default();
            g["review_count"] = json!(count);
            g["next_task"] = first;
        }
        view["goals"]
            .as_array_mut()
            .unwrap()
            .retain(|g| !g["tasks"].as_array().unwrap().is_empty());
    }
}

#[test]
fn literal_rules_require_evidence_and_project_agreement() {
    let t = Task {
        id: "T-demo-20270101-work".into(),
        title: "checkout billing".into(),
        ..Default::default()
    };
    let a = json!({"project":"demo","rules":["checkout"]});
    let veto = json!({"project":"demo","rules":["checkout","!billing"]});
    let foreign = json!({"project":"another","rules":["checkout"]});
    assert_eq!(classify(&t, &[&a, &foreign]), Some(0));
    assert_eq!(classify(&t, &[&a, &a]), None);
    assert_eq!(classify(&t, &[&veto]), None);
    let conditional = Task {
        title: "Ship update after checkout".into(),
        ..t.clone()
    };
    assert_eq!(classify(&conditional, &[&a]), None);
    assert!(!keyword_match("billing", "bill"));
    assert!(keyword_match("发布失败", "发布"));
    assert!(!keyword_match("billing", ".*"));
}

// A proposal may supply features, never the answer key for its own evaluation.
fn evolve(pool: &Pool, saved: &Value, view: &mut Value, runtime: Option<&str>) {
    if runtime == Some("none")
        || view["batch_review"]["runtime"]
            .as_str()
            .is_none_or(|r| r.starts_with("rules:"))
    {
        return;
    }
    let mut candidate = view.clone();
    let Some(gs) = candidate["goals"].as_array_mut() else {
        return;
    };
    for g in gs {
        g["rules"] = Value::Null;
    }
    candidate["feedback"] = json!(true);
    learn_rules(pool, &mut candidate, runtime);
    let mut proposed = vec![];
    for (n, g) in candidate["goals"].as_array().unwrap().iter().enumerate() {
        for term in g["rules"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            proposed.push((n, term.to_owned()));
        }
    }
    // Previously corrected assignments supply both positive and negative examples.
    for (id, wrong) in saved["corrections"].as_object().into_iter().flatten() {
        let Some(t) = pool.get(id) else { continue };
        let phrase = t
            .title
            .split_whitespace()
            .take(5)
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if phrase.chars().count() < 10 {
            continue;
        }
        for (n, g) in view["goals"].as_array().unwrap().iter().enumerate() {
            if g["project"] != project(t) {
                continue;
            }
            if g["goal"] == *wrong {
                proposed.push((n, format!("!{phrase}")));
            } else if g["tasks"].as_array().unwrap().iter().any(|v| v == id) {
                proposed.push((n, phrase.clone()));
            }
        }
    }
    let source = candidate["rule_source"].clone();
    let mut summary = regress(pool, saved, view, proposed);
    summary["runtime"] = source;
    view["learning"] = summary;
}

fn regress(
    pool: &Pool,
    saved: &Value,
    view: &mut Value,
    mut proposals: Vec<(usize, String)>,
) -> Value {
    let goals = view["goals"].as_array_mut().unwrap();
    let mut cases = Vec::new();
    let mut seen = BTreeSet::new();
    let mut ambiguous = BTreeSet::new();
    let mut positives = BTreeSet::new();
    for g in saved["goals"].as_array().into_iter().flatten() {
        if g["goal"] == UNASSIGNED {
            continue;
        }
        let Some(n) = goals
            .iter()
            .position(|v| v["project"] == g["project"] && v["goal"] == g["goal"])
        else {
            continue;
        };
        for id in g["tasks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let Some(t) = pool.get(id) else { continue };
            if g["project"] != project(t) {
                continue;
            }
            if !seen.insert(id) {
                ambiguous.insert(id);
            }
            if saved["unverified"]
                .as_array()
                .is_some_and(|xs| xs.iter().any(|v| v == id))
            {
                continue;
            }
            cases.push((t, n));
            positives.insert(n);
        }
    }
    cases.retain(|(t, _)| !ambiguous.contains(t.id.as_str()));
    let predict = |gs: &[Value], t: &Task| classify(t, &gs.iter().collect::<Vec<_>>());
    let mut prev = cases
        .iter()
        .map(|(t, _)| predict(goals, t))
        .collect::<Vec<_>>();
    let mut added = vec![];
    let mut rejected = 0;
    proposals.sort_by_key(|(_, term)| (!term.starts_with('!'), std::cmp::Reverse(term.len())));
    for (n, term) in proposals {
        if !positives.contains(&n) || n >= goals.len() {
            continue;
        }
        let raw = term.trim_start_matches('!');
        if raw.chars().count() < 2
            || raw.len() > 160
            || goals[n]["rules"]
                .as_array()
                .is_none_or(|rs| rs.len() >= 128 || rs.iter().any(|x| x == &term))
        {
            continue;
        }
        let impacted = cases
            .iter()
            .enumerate()
            .filter(|(_, (t, _))| {
                goals[n]["project"] == project(t)
                    && (keyword_match(&t.title.to_lowercase(), raw)
                        || keyword_match(&format!("{} {}", t.goal, t.branch).to_lowercase(), raw))
            })
            .map(|(j, _)| j)
            .collect::<Vec<_>>();
        if impacted.is_empty() {
            rejected += 1;
            continue;
        }
        goals[n]["rules"].as_array_mut().unwrap().push(json!(term));
        let mut changes = vec![];
        let mut gain = false;
        let mut regression = false;
        for j in impacted {
            let (t, expected) = cases[j];
            // A recorded wrong destination is a negative test even when the
            // old classifier abstains. Never veto a known member of this goal.
            if term.starts_with('!') && keyword_match(&t.title.to_lowercase(), raw) {
                if expected == n {
                    regression = true;
                    break;
                }
                if saved["corrections"][&t.id] == goals[n]["goal"] {
                    gain = true;
                }
            }
            let next = predict(goals, t);
            if next == prev[j] {
                continue;
            }
            if next == Some(expected) || (next.is_none() && prev[j] != Some(expected)) {
                gain = true;
            } else {
                regression = true;
                break;
            }
            changes.push((j, next));
        }
        if gain && !regression {
            for (j, next) in changes {
                prev[j] = next;
            }
            added.push(json!({"goal":goals[n]["goal"],"term":term}));
        } else {
            goals[n]["rules"].as_array_mut().unwrap().pop();
            rejected += 1;
        }
    }
    json!({"tested":cases.len(),"accepted":added,"rejected":rejected})
}

#[test]
fn learning_rejects_regression_and_does_not_grade_its_own_guesses() {
    let mut pool = Pool::new();
    for (id, title) in [
        ("a", "checkout receipts"),
        ("b", "checkout"),
        ("c", "unconfirmed"),
    ] {
        let id = format!("T-app-20270101-{id}");
        pool.insert(
            id.clone(),
            Task {
                id,
                title: title.into(),
                ..Default::default()
            },
        );
    }
    let saved = json!({"goals":[{"project":"app","goal":"pay","tasks":["T-app-20270101-a","T-app-20270101-c"],"rules":[]},{"project":"app","goal":"cart","tasks":["T-app-20270101-b"],"rules":["checkout"]}],"unverified":["T-app-20270101-c"]});
    let mut view = saved.clone();
    let audit = regress(
        &pool,
        &saved,
        &mut view,
        vec![
            (0, "checkout".into()),
            (0, "unconfirmed".into()),
            (1, "!checkout receipts".into()),
            (0, "receipts".into()),
        ],
    );
    assert_eq!(audit["tested"], 2);
    assert_eq!(audit["rejected"], 2);
    assert_eq!(view["goals"][0]["rules"], json!(["receipts"]));
    assert_eq!(
        view["goals"][1]["rules"],
        json!(["checkout", "!checkout receipts"])
    );
}

#[test]
fn known_wrong_destination_is_a_counterexample_even_when_rules_abstain() {
    let id = "T-app-20270101-review";
    let t = Task {
        id: id.into(),
        title: "billing retry policy".into(),
        ..Default::default()
    };
    let other = Task {
        id: "T-app-20270101-credit".into(),
        title: "credit refund".into(),
        ..Default::default()
    };
    let pool = Pool::from([(id.to_owned(), t), (other.id.clone(), other)]);
    let saved = json!({"corrections":{(id):"refund"},"goals":[{"project":"app","goal":"pay","tasks":[id],"rules":[]},{"project":"app","goal":"refund","tasks":["T-app-20270101-credit"],"rules":[]}]});
    let mut view = saved.clone();
    let audit = regress(
        &pool,
        &saved,
        &mut view,
        vec![(1, "!billing retry policy".into()), (1, "!credit".into())],
    );
    assert_eq!(audit["accepted"].as_array().unwrap().len(), 1);
    assert_eq!(view["goals"][1]["rules"], json!(["!billing retry policy"]));
}
