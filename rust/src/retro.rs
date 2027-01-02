//! `harness retro`: what the journal says about how the engineer has been working.
//!
//! Numbers first, then the few suggestions the numbers support. This is the raw material for getting
//! better: a pattern here becomes a lesson, and a lesson that recurs becomes a check.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

use crate::config;
use crate::economics;
use crate::inbox;
use crate::journal;
use crate::memory;
use crate::paths::Project;
use crate::tasks;
use crate::util::{self, Result};

/// Counts, remembering first-seen order; ties in `most_common` keep it, as Python's `Counter` does.
#[derive(Default)]
struct Counter {
    entries: Vec<(String, i64)>,
}

impl Counter {
    fn count(&mut self, name: &str) {
        match self.entries.iter_mut().find(|(key, _)| key == name) {
            Some((_, count)) => *count += 1,
            None => self.entries.push((name.to_string(), 1)),
        }
    }

    fn get(&self, name: &str) -> i64 {
        self.entries
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, count)| *count)
            .unwrap_or(0)
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn most_common(&self, limit: usize) -> Vec<(String, i64)> {
        let mut entries = self.entries.clone();
        entries.sort_by(|a, b| b.1.cmp(&a.1)); // a stable sort: equal counts stay first-seen
        entries.truncate(limit);
        entries
    }
}

/// ``proof ×2, summary ×1`` — the few things that happen most.
fn top(counter: &Counter, limit: usize) -> String {
    counter
        .most_common(limit)
        .iter()
        .map(|(name, count)| format!("{} ×{}", name, count))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `statistics.median`: the middle value, or the mean of the two middle ones.
fn median(values: &mut [f64]) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let middle = values.len() / 2;
    if values.len() % 2 == 1 {
        values[middle]
    } else {
        (values[middle - 1] + values[middle]) / 2.0
    }
}

fn field<'a>(event: &'a Value, key: &str) -> Option<&'a str> {
    event.get(key).and_then(Value::as_str)
}

/// A word for a field that may be absent or empty, as the Python's `event.get(key) or fallback`.
fn word_or<'a>(event: &'a Value, key: &str, fallback: &'a str) -> &'a str {
    field(event, key)
        .filter(|word| !word.is_empty())
        .unwrap_or(fallback)
}

/// `summarize` reads the whole journal and keeps what the window and the project cover.
fn in_window(event: &Value, since: &str, project_id: Option<&str>) -> bool {
    if field(event, "ts").unwrap_or("") < since {
        return false;
    }
    let Some(project_id) = project_id else {
        return true;
    };
    match field(event, "project") {
        None => true,
        Some(found) => found == project_id || field(event, "project_id") == Some(project_id),
    }
}

/// How much of the time at work went to checks: (percent, seconds of checks, seconds at work).
///
/// At work is every turn, from the human's message to the end of the answer, and every check, wherever it
/// ran. Turns or checks side by side count once. None when no turn was recorded: a tool whose hooks do not
/// report the end of a turn has nothing to compare with.
fn verification_share(runs: &[&Value], turns: &[&Value]) -> Option<(i64, i64, i64)> {
    let span = |event: &&Value| -> Option<(i64, i64)> {
        let end = util::parse_iso(field(event, "ts")?).ok()?.timestamp();
        let took = event
            .get("duration_s")
            .and_then(Value::as_f64)?
            .max(0.0)
            .round() as i64;
        Some((end - took, end))
    };
    let checks: Vec<(i64, i64)> = runs
        .iter()
        .filter(|event| field(event, "label") != Some("lease-cleanup"))
        .filter_map(span)
        .collect();
    let turns: Vec<(i64, i64)> = turns.iter().filter_map(span).collect();
    if turns.is_empty() {
        return None;
    }
    let checked = covered(checks.clone());
    let worked = covered(checks.into_iter().chain(turns).collect());
    (worked > 0).then(|| (100 * checked / worked, checked, worked))
}

/// The seconds a set of spans covers, overlaps once.
fn covered(mut spans: Vec<(i64, i64)>) -> i64 {
    spans.sort_unstable();
    let mut until = i64::MIN;
    let mut total = 0;
    for (start, end) in spans {
        total += (end - start.max(until)).max(0);
        until = until.max(end);
    }
    total
}

/// Where the engineer's time went (Python defaults: `days=7`, `project=None`): the same lines the
/// Python prints, in the same order.
pub fn summarize(days: i64, project: Option<&Project>) -> Result<Vec<String>> {
    let seconds = days
        .checked_mul(86_400)
        .ok_or_else(|| util::HarnessError::new("that is more time than there is"))?;
    let since = util::iso(util::now() - util::time_delta(seconds)?);
    let project_id = project.map(|project| project.id());
    let wanted = project_id.as_deref();
    let events: Vec<Value> = journal::tail(20_000, &[], "")
        .into_iter()
        .filter(|event| in_window(event, &since, wanted))
        .collect();
    let mut by_kind: HashMap<&str, Vec<&Value>> = HashMap::new();
    for event in &events {
        let kind = field(event, "kind").unwrap_or("");
        by_kind.entry(kind).or_default().push(event);
    }
    let of = |kind: &str| -> Vec<&Value> { by_kind.get(kind).cloned().unwrap_or_default() };

    let mut lines = vec![format!(
        "Retro — last {} day(s){}",
        days,
        match wanted {
            Some(project_id) => format!(" — project {}", project_id),
            None => String::new(),
        }
    )];
    if events.is_empty() {
        lines.push("Nothing recorded yet.".to_string());
        return Ok(lines);
    }
    let mut suggestions: Vec<String> = Vec::new();

    let opened = of("task.new");
    let transitions = of("task.state");
    let with_state = |state: &str| -> Vec<&Value> {
        transitions
            .iter()
            .filter(|event| field(event, "state") == Some(state))
            .copied()
            .collect()
    };
    let closed = with_state("done");
    let stalled = with_state("stalled");
    let cancelled = with_state("cancelled");
    let blocked = with_state("blocked");
    let mut created_at: HashMap<&str, &str> = HashMap::new();
    for event in &opened {
        if let Some(task) = field(event, "task") {
            if let Some(ts) = field(event, "ts") {
                created_at.insert(task, ts); // the last `task.new` of a task wins
            }
        }
    }
    let mut lead_times: Vec<f64> = Vec::new();
    for event in &closed {
        let Some(task) = field(event, "task") else {
            continue;
        };
        if let Some(start) = created_at.get(task).filter(|start| !start.is_empty()) {
            let ts = field(event, "ts").unwrap_or("");
            lead_times.push((util::parse_iso(ts)? - util::parse_iso(start)?).num_seconds() as f64);
        }
    }
    let mut line = format!(
        "Tasks: {} opened, {} done, {} cancelled, {} blocked, {} stalled",
        opened.len(),
        closed.len(),
        cancelled.len(),
        blocked.len(),
        stalled.len()
    );
    if !lead_times.is_empty() {
        let whole = median(&mut lead_times) as i64;
        line += &format!(
            "; median time to done {}",
            util::human_delta(util::time_delta(whole)?)
        );
    }
    lines.push(line);
    if !stalled.is_empty() {
        suggestions.push(format!(
            "{} task(s) stalled: read their handoffs, and write the cause down as a lesson \
             (`harness lesson add`).",
            stalled.len()
        ));
    }

    let refusals = of("stop.block");
    let stalls = of("stop.stall");
    if !refusals.is_empty() || !stalls.is_empty() {
        let mut open_items = Counter::default();
        for event in &refusals {
            if let Some(open) = event.get("open").and_then(Value::as_array) {
                for item in open {
                    open_items.count(item.as_str().unwrap_or("?"));
                }
            }
        }
        let most = if open_items.is_empty() {
            String::new()
        } else {
            format!(" — most often open: {}", top(&open_items, 3))
        };
        lines.push(format!(
            "Stop gate: {} refusal(s){}; {} stall(s)",
            refusals.len(),
            most,
            stalls.len()
        ));
    }

    let runs = of("evidence");
    if !runs.is_empty() {
        let failed: Vec<&Value> = runs
            .iter()
            .filter(|event| match event.get("exit_code") {
                Some(value) if !value.is_null() => value.as_f64() != Some(0.0),
                _ => false,
            })
            .copied()
            .collect();
        let mut failing = Counter::default();
        for event in &failed {
            failing.count(word_or(event, "label", "run"));
        }
        let most = if failing.is_empty() {
            String::new()
        } else {
            format!(" ({})", top(&failing, 3))
        };
        lines.push(format!(
            "Verification: {} recorded run(s), {} failed{}",
            runs.len(),
            failed.len(),
            most
        ));
        if let Some((share, checked, worked)) = verification_share(&runs, &of("turn")) {
            lines.push(format!(
                "Time on verification: {share}% ({} of {} at work)",
                util::human_delta(util::time_delta(checked)?),
                util::human_delta(util::time_delta(worked)?)
            ));
            if share > 50 {
                suggestions.push(
                    "More than half the time went to checks: name what is low-risk under `[risk.low]` in \
                     .harness/project.toml, or split the gate into `[[gates.part]]`."
                        .to_string(),
                );
            }
        }
        if failing.get("verify") >= 3 {
            suggestions.push(format!(
                "The project gate failed {} times: run the narrowest check that proves a change first, \
                 the full gate once at the end.",
                failing.get("verify")
            ));
        }
    }

    let requests = of("auth.request");
    let approved = of("auth.approve");
    let denied = of("auth.denied");
    // As many requests as were asked for: one answer may settle several.
    let settled = |answers: &[&Value]| {
        answers
            .iter()
            .map(|answer| crate::auth::settled(answer))
            .sum::<usize>()
    };
    let automatic = of("auth.auto");
    let refused = of("auth.deny");
    let grants = of("auth.promote");
    if !requests.is_empty() || !automatic.is_empty() || !refused.is_empty() {
        let mut scenarios = Counter::default();
        for event in &requests {
            scenarios.count(word_or(event, "scenario", "?"));
        }
        let most = if scenarios.is_empty() {
            String::new()
        } else {
            format!(" ({})", top(&scenarios, 3))
        };
        lines.push(format!(
            "Authorization: {} request(s){} — {} approved, {} denied, {} automatic (standing grants), \
             {} refused by policy; {} standing grant(s) created",
            requests.len(),
            most,
            settled(&approved),
            settled(&denied),
            automatic.len(),
            refused.len(),
            grants.len()
        ));
        // Execution stops include unattended terminals and mistyped targets.
        // Older tty receipts cannot tell these apart from an explicit no.
        let explicit = denied
            .iter()
            .filter(|event| match field(event, "via") {
                None | Some("" | "asker") => false,
                Some("tty") => event["implicit_denial"] == false,
                Some(_) => true,
            })
            .count();
        if explicit >= 2 {
            suggestions.push(format!(
                "Requests were denied {} times: the agent is reaching for things the human does not \
                 want; say so in memory (`harness memory add --type feedback`).",
                explicit
            ));
        }
    }

    let inside = of("auth.script_hit");
    if !inside.is_empty() {
        let mut entries = Counter::default();
        for event in &inside {
            entries.count(word_or(event, "entry", "?"));
        }
        lines.push(format!(
            "Let through inside a script: {} command(s) that ask when typed on their own ({})",
            inside.len(),
            top(&entries, 3)
        ));
        suggestions.push(
            "Give those entry points a rule of their own: `[[auth.rule]]` in .harness/project.toml."
                .to_string(),
        );
    }
    let unread = of("auth.unclassified");
    if !unread.is_empty() {
        lines.push(format!(
            "Let through unread: {} command(s), because the environment could not be told; last: {}",
            unread.len(),
            word_or(unread[unread.len() - 1], "what", "?")
        ));
        suggestions.push(
            "Name the cluster on the line (`--context`), or list what is production under \
             `[environments]` in engineer.toml."
                .to_string(),
        );
    }

    let delegated: Vec<&Value> = of("delegate").into_iter().chain(of("drive.pass")).collect();
    if !delegated.is_empty() {
        let mut tiers = Counter::default();
        let mut seconds = 0f64;
        for event in &delegated {
            tiers.count(word_or(event, "tier", "?"));
            seconds += event
                .get("duration_s")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
        }
        let share = 100.0 * tiers.get("flash") as f64 / delegated.len().max(1) as f64;
        // Python's round(): half away is not its way, `.0` formatting rounds half to even like it.
        let rounded = format!("{:.0}", share);
        lines.push(format!(
            "Delegation: {} run(s) — {}; flash share {}%; {} in all",
            delegated.len(),
            top(&tiers, 4),
            rounded,
            util::human_delta(util::time_delta(seconds as i64)?)
        ));
        if delegated.len() >= 5 && share < 60.0 {
            suggestions.push(format!(
                "Only {}% of delegated work went to the flash tier: keep the flagship for design, \
                 review and hard bugs.",
                rounded
            ));
        }
    }

    if let Some(project) = project {
        let used = crate::usage::report(project, days, "", None)?;
        if used.known > 0 {
            lines.extend(
                crate::usage::share_line(&used)
                    .map(|line| format!("Tokens: {line} (`harness economics usage`)")),
            );
            suggestions.extend(used.notes);
        }
    }

    let triaged = of("inbox.triage");
    if !triaged.is_empty() {
        let mut kinds = Counter::default();
        for event in &triaged {
            kinds.count(word_or(event, "message_kind", "?"));
        }
        lines.push(format!(
            "Human messages triaged: {} — {}",
            triaged.len(),
            top(&kinds, 7)
        ));
    }

    let learned = of("lesson.add");
    let recurred = of("lesson.again");
    let promoted = of("lesson.promote");
    if !learned.is_empty() || !recurred.is_empty() || !promoted.is_empty() {
        lines.push(format!(
            "Lessons: {} new, {} recurred, {} promoted to checks",
            learned.len(),
            recurred.len(),
            promoted.len()
        ));
    }
    for lesson in memory::lessons(wanted, false)
        .into_iter()
        .filter(|lesson| lesson.count > 1)
        .take(3)
    {
        suggestions.push(format!(
            "Lesson {} came back {} times and is still prose. {}",
            lesson.id,
            lesson.count,
            lesson.advice().join(" ")
        ));
    }

    let waived = of("dod.waive");
    if !waived.is_empty() {
        lines.push(format!(
            "Waivers: {} Definition-of-Done item(s) waived",
            waived.len()
        ));
        if waived.len() >= 3 {
            suggestions.push(format!(
                "{} items were waived: an item that is always waived is the wrong item — change the \
                 project's Definition of Done.",
                waived.len()
            ));
        }
    }

    if !suggestions.is_empty() {
        lines.push(String::new());
        lines.push("Suggestions".to_string());
        for suggestion in suggestions {
            lines.push(format!("- {}", suggestion));
        }
    }
    Ok(lines)
}

/// How many requests it takes to judge the approvals, and the share the human should at least answer.
const APPROVALS_ENOUGH: usize = 5;
const APPROVALS_ANSWERED: f64 = 0.2;

/// Approvals that are asked for and hardly ever answered: they stop nothing and hold work up.
///
/// A prompt the agent tool puts up itself is left out: it is answered on the spot, or not at all.
fn idle_approvals(project: Option<&Project>, since: &str, days: i64) -> Option<String> {
    let asked: Vec<Value> = crate::auth::requests(project, &[])
        .unwrap_or_default()
        .into_iter()
        .filter(|request| {
            field(request, "created").is_some_and(|at| at >= since)
                && field(request, "origin") != Some("native")
                && field(request, "state") != Some(crate::auth::NEEDS_PLAN)
        })
        .collect();
    // Whoever takes an answered request back leaves who had answered it.
    let by_human = |request: &&Value| {
        if request["state"] == "denied"
            && request["via"] == "tty"
            && request["implicit_denial"] != false
        {
            return false;
        }
        !field(request, "by").unwrap_or("").is_empty()
            || !matches!(field(request, "via").unwrap_or(""), "" | "asker")
    };
    let answered = asked.iter().filter(by_human).count();
    if asked.len() < APPROVALS_ENOUGH || answered as f64 >= asked.len() as f64 * APPROVALS_ANSWERED
    {
        return None;
    }
    let ended = |state: &str| {
        asked
            .iter()
            .filter(|one| !by_human(one) && field(one, "state") == Some(state))
            .count()
    };
    let mut words: BTreeMap<&str, usize> = BTreeMap::new();
    for request in &asked {
        *words
            .entry(field(request, "what").unwrap_or(""))
            .or_default() += 1;
    }
    let again = words
        .into_iter()
        .max_by_key(|(_, times)| *times)
        .filter(|(_, times)| *times > 2);
    let contract = asked
        .iter()
        .any(|one| !by_human(&one) && field(one, "origin") == Some("contract"));
    let unconfirmed = ended("denied");
    let stops = if unconfirmed > 0 {
        format!(", {unconfirmed} stopped without a confirmed answer")
    } else {
        String::new()
    };
    Some(format!(
        "[context-not-control] {} approval(s) asked for in {} day(s), {} answered by the human: {} lapsed, {} taken \
         back, {} waiting{stops}.{} A question nobody answers protects nothing and holds work up. The human can allow what \
         can be undone (`harness auth grant`) and take out a rule that stops nothing (`harness auth policy --edit`).{}",
        asked.len(),
        days,
        answered,
        ended("expired"),
        ended("withdrawn"),
        ended("pending"),
        again.map_or(String::new(), |(what, times)| {
            format!(" Filed {times} times in the same words: \"{}\".", util::one_line(what, 90))
        }),
        if contract {
            " A change to the project contract is asked about every time: one answer settles it for every checkout \
             that waits with it."
        } else {
            ""
        }
    ))
}

/// How many renewals of one waiver make it a decision rather than a waiver: at the second the human
/// already has to allow it, and from the third `harness retro --hygiene` asks for the decision
/// itself. No number is the right one on its own, so it is the lowest that shows a pattern.
pub const RENEWALS: usize = 3;

/// Every item of `project` whose waiver has been renewed `least` times or more, as (task, item).
/// Read from the task records, not from the journal window: a waiver renewed over months would
/// fall outside any window, and it is the standing state that is the finding.
fn renewed_often(
    project: Option<&Project>,
    least: usize,
) -> Result<Vec<(String, crate::tasks::Item)>> {
    let mut found = Vec::new();
    for task in tasks::all_tasks()? {
        // By the project's id, not by the spelling of its path: on macOS a sandbox under
        // /var/folders is reached as /private/var/folders too, and the same project then fails to
        // match itself.
        if project.is_some_and(|project| Project::lenient(&task.root).id() != project.id()) {
            continue;
        }
        for item in &task.dod {
            if item.status == "waived" && item.waive_renewals.len() >= least {
                found.push((task.named(), item.clone()));
            }
        }
    }
    Ok(found)
}

/// Day-1 / anti-bureaucracy hygiene audit (`harness retro --hygiene`).
///
/// Guards against harness itself accumulating maintenance tax, process theater, or micromanagement
/// loops: surfaces unpromoted recurring lessons, high waiver/removal churn, human attention
/// overload, and oversized project rule surfaces.
pub fn hygiene(days: i64, project: Option<&Project>) -> Result<Vec<String>> {
    let seconds = days
        .checked_mul(86_400)
        .ok_or_else(|| util::HarnessError::new("that is more time than there is"))?;
    let since = util::iso(util::now() - util::time_delta(seconds)?);
    let project_id = project.map(|project| project.id());
    let wanted = project_id.as_deref();
    let events: Vec<Value> = journal::tail(20_000, &[], "")
        .into_iter()
        .filter(|event| in_window(event, &since, wanted))
        .collect();

    let mut lines = vec![format!(
        "Day-1 hygiene — last {} day(s){}",
        days,
        match wanted {
            Some(id) => format!(" — project {}", id),
            None => String::new(),
        }
    )];
    let mut findings: Vec<String> = Vec::new();

    // 1. Open & Humble / Learn Once: recurring lessons still sitting as prose.
    let recurring: Vec<_> = memory::lessons(wanted, false)
        .into_iter()
        .filter(|lesson| lesson.count >= 2)
        .collect();
    for lesson in recurring.iter().take(5) {
        findings.push(format!(
            "[learn-once] Lesson {} recurred {} times and is still prose. {} Delete it if obsolete.",
            lesson.id,
            lesson.count,
            lesson.advice().join(" ")
        ));
    }

    // 2. Always Day 1 / Pragmatic: rubber-stamp or high-churn DoD gates.
    let waived = events
        .iter()
        .filter(|event| field(event, "kind") == Some("dod.waive"))
        .count();
    let removed = events
        .iter()
        .filter(|event| field(event, "kind") == Some("dod.rm"))
        .count();
    if waived + removed >= 3 {
        findings.push(format!(
            "[process-theater] {} DoD item(s) waived and {} removed in {} day(s) — a gate that is \
             repeatedly bypassed is the wrong gate; tighten it or delete it from `.harness/project.toml`.",
            waived, removed, days
        ));
    }

    // 2b. A waiver renewed and renewed again is the requirement deleted without a decision: the
    //     renewals are on the item, so the finding is read from the tasks and not from the window.
    for (task, item) in renewed_often(project, RENEWALS)? {
        findings.push(format!(
            "[process-theater] {} on {} has been waived and renewed {} times (first due back {}) — \
             decide: say this requirement does not apply here and take it off the list \
             (`harness dod rm {} --why \"<why the scope changed>\"` on the record), or do the work.",
            item.id,
            task,
            item.waive_renewals.len(),
            item.waive_renewals.first().map(|first| first.from.as_str()).unwrap_or("?"),
            item.id
        ));
    }

    // 3. Context, not Control: human attention overload (decisions > budget or nudge loops).
    let home = crate::paths::home();
    let mut over_budget_tasks: Vec<String> = Vec::new();
    if let Ok(all_tasks) = tasks::all_tasks() {
        for task in all_tasks {
            if let Some(proj) = project {
                if Project::lenient(&task.root).id() != proj.id() {
                    continue;
                }
            }
            if task.updated.as_str() < since.as_str()
                && !tasks::OPEN_STATES.contains(&task.state.as_str())
            {
                continue;
            }
            let msgs = inbox::for_task_in(&home, &task.id);
            let decisions = msgs.iter().filter(|m| m.kind == "decision").count() as i64;
            if decisions > economics::DECISION_BUDGET {
                over_budget_tasks.push(format!("{} ({} decisions)", task.id, decisions));
            }
        }
    }
    if !over_budget_tasks.is_empty() {
        findings.push(format!(
            "[context-not-control] Human decision budget (>{}) exceeded on {} — front-load context \
             and decision boundaries (`harness template context-brief`) or convert repeat approvals \
             into standing grants (`harness auth grants`).",
            economics::DECISION_BUDGET,
            over_budget_tasks.join(", ")
        ));
    }
    findings.extend(idle_approvals(project, &since, days));
    if let Some(proj) = project {
        let nudges = inbox::messages(proj)
            .into_iter()
            .filter(|m| m.at.as_str() >= since.as_str() && economics::is_nudge(m))
            .count();
        if nudges >= 5 {
            findings.push(format!(
                "[attention-tax] {} short human nudge(s) in {} day(s) — check why sessions needed \
                 pushing instead of running to DoD (`harness brief`, `harness dod check`).",
                nudges, days
            ));
        }

        // 4. Maintenance tax: bloated custom DoD list or oversized always-loaded AGENTS.md.
        if let Ok(cfg) = config::load_project(proj) {
            if cfg.dod.item.len() > 10 {
                findings.push(format!(
                    "[maintenance-tax] `.harness/project.toml` defines {} custom DoD items (>10) — \
                     prune overlapping or low-signal checks so gates stay fast and trusted.",
                    cfg.dod.item.len()
                ));
            }
        }
        let agents_md = proj.root.join("AGENTS.md");
        if let Ok(text) = std::fs::read_to_string(&agents_md) {
            let chars = text.chars().count();
            if chars > 12_000 {
                findings.push(format!(
                    "[maintenance-tax] `AGENTS.md` is {} characters (>12000) — always-loaded prose \
                     taxes every session; move method into on-demand playbooks or deterministic scripts.",
                    chars
                ));
            }
        }
    }

    if findings.is_empty() {
        lines.push(format!(
            "Clean — no bureaucracy, process-theater, or maintenance-tax flags in the last {} day(s).",
            days
        ));
    } else {
        lines.push(format!("Findings: {}", findings.len()));
        for finding in findings {
            lines.push(format!("- {}", finding));
        }
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Env;
    use crate::util::TempDir;
    use serde_json::json;

    /// A scratch engineer home with the clock pinned; the env must outlive every use of the home.
    fn sandbox(prefix: &str) -> (TempDir, Env) {
        let dir = TempDir::new(prefix).expect("scratch directory");
        let env = Env::set(&[
            (
                "HARNESS_HOME",
                dir.path().join("home").to_str().expect("utf-8 path"),
            ),
            ("HARNESS_NOW", "2026-06-08T12:00:00Z"),
        ]);
        (dir, env)
    }

    fn project_in(dir: &TempDir, name: &str, id: &str) -> Project {
        let repo = dir.path().join(name);
        std::fs::create_dir_all(repo.join(".harness")).unwrap();
        std::fs::write(
            repo.join(".harness/project.toml"),
            format!("[project]\nid = \"{}\"\n", id),
        )
        .unwrap();
        Project::new(&repo)
    }

    #[test]
    fn an_empty_journal_reports_nothing_recorded_yet() {
        let (_dir, _env) = sandbox("retro-empty-");
        assert_eq!(
            summarize(7, None).unwrap(),
            vec!["Retro — last 7 day(s)", "Nothing recorded yet."]
        );
    }

    #[test]
    fn tasks_lines_count_states_and_median_lead_time() {
        let (_dir, mut env) = sandbox("retro-tasks-");
        env.set_more("HARNESS_NOW", "2026-06-02T09:00:00Z");
        journal::log("task.new", None, vec![("task", Value::from("T-1"))]);
        env.set_more("HARNESS_NOW", "2026-06-02T10:30:00Z");
        journal::log(
            "task.state",
            None,
            vec![("task", Value::from("T-1")), ("state", Value::from("done"))],
        );
        journal::log(
            "task.state",
            None,
            vec![
                ("task", Value::from("T-2")),
                ("state", Value::from("stalled")),
            ],
        );
        env.set_more("HARNESS_NOW", "2026-06-08T12:00:00Z");
        let lines = summarize(7, None).unwrap();
        assert!(lines.contains(
            &"Tasks: 1 opened, 1 done, 0 cancelled, 0 blocked, 1 stalled; median time to done 1h30m".to_string()
        ));
        assert!(lines.contains(&"- 1 task(s) stalled: read their handoffs, and write the cause down as a lesson (`harness lesson add`).".to_string()));
    }

    #[test]
    fn an_answer_counts_for_every_request_it_settled() {
        let (_dir, _env) = sandbox("retro-also-");
        for _ in 0..5 {
            journal::log(
                "auth.request",
                None,
                vec![("scenario", json!("owner-decision"))],
            );
        }
        journal::log("auth.approve", None, vec![("also", json!(["R-2", "R-3"]))]);
        journal::log("auth.denied", None, vec![("also", json!(["R-5"]))]);
        let said = summarize(7, None).unwrap().join("\n");
        assert!(
            said.contains("Authorization: 5 request(s) (owner-decision ×5) — 3 approved, 2 denied"),
            "{said}"
        );
    }

    #[test]
    fn terminal_defaults_count_as_stops_but_not_preferences_or_replies() {
        let (dir, _env) = sandbox("retro-defaults-");
        let project = project_in(&dir, "defaults-repo", "defaults");
        for i in 0..5 {
            let (r, _) = crate::auth::file_request(
                Some(&project),
                "shared-change",
                &format!("docs-{i}"),
                "update",
                "",
                "",
                "declared",
                "",
                "",
                "",
                "",
                "",
            )
            .unwrap();
            if i < 2 {
                crate::auth::decline_at_keyboard(r["id"].as_str().unwrap(), "").unwrap();
            }
        }
        let message = idle_approvals(Some(&project), "2000-01-01", 7).unwrap();
        assert!(message.contains("0 answered by the human"), "{message}");
        assert!(
            message.contains("2 stopped without a confirmed answer"),
            "{message}"
        );
        journal::log("auth.denied", None, vec![("via", json!("tty"))]);
        journal::log("auth.denied", None, vec![("via", json!("chat"))]);
        let said = summarize(7, None).unwrap().join("\n");
        assert!(said.contains("4 denied"), "{said}");
        assert!(!said.contains("Requests were denied"), "{said}");
    }

    #[test]
    fn the_other_sections_read_the_journal_kinds() {
        let (_dir, _env) = sandbox("retro-lines-");
        journal::log(
            "stop.block",
            None,
            vec![("open", json!(["proof", "summary", "proof"]))],
        );
        journal::log("stop.stall", None, vec![]);
        journal::log(
            "evidence",
            None,
            vec![("exit_code", json!(0)), ("label", json!("verify"))],
        );
        journal::log(
            "evidence",
            None,
            vec![("exit_code", json!(3)), ("label", json!("verify"))],
        );
        journal::log(
            "evidence",
            None,
            vec![("exit_code", json!(2)), ("label", json!("idempotency"))],
        );
        journal::log(
            "auth.request",
            None,
            vec![("scenario", json!("push-force"))],
        );
        journal::log("auth.approve", None, vec![]);
        journal::log("auth.denied", None, vec![("via", json!("chat"))]);
        journal::log(
            "auth.denied",
            None,
            vec![("via", json!("tty")), ("implicit_denial", json!(false))],
        );
        journal::log("auth.auto", None, vec![]);
        journal::log("auth.deny", None, vec![]);
        journal::log("auth.promote", None, vec![]);
        journal::log(
            "delegate",
            None,
            vec![("tier", json!("flash")), ("duration_s", json!(60))],
        );
        journal::log(
            "drive.pass",
            None,
            vec![("tier", json!("flagship")), ("duration_s", json!(600))],
        );
        journal::log(
            "inbox.triage",
            None,
            vec![("message_kind", json!("decision"))],
        );
        journal::log("dod.waive", None, vec![]);
        journal::log(
            "auth.unclassified",
            None,
            vec![(
                "what",
                json!("which cluster this reaches: kubectl apply -f x.yaml"),
            )],
        );
        journal::log(
            "auth.script_hit",
            None,
            vec![
                ("entry", json!("make ship")),
                ("rule", json!("publish.registry")),
            ],
        );
        let lines = summarize(7, None).unwrap();
        for expected in [
            "Stop gate: 1 refusal(s) — most often open: proof ×2, summary ×1; 1 stall(s)",
            "Verification: 3 recorded run(s), 2 failed (verify ×1, idempotency ×1)",
            "Authorization: 1 request(s) (push-force ×1) — 1 approved, 2 denied, 1 automatic (standing grants), 1 refused by policy; 1 standing grant(s) created",
            "Delegation: 2 run(s) — flash ×1, flagship ×1; flash share 50%; 11m in all",
            "Human messages triaged: 1 — decision ×1",
            "Let through inside a script: 1 command(s) that ask when typed on their own (make ship ×1)",
            "Let through unread: 1 command(s), because the environment could not be told; last: which cluster this reaches: kubectl apply -f x.yaml",
            "Waivers: 1 Definition-of-Done item(s) waived",
        ] {
            assert!(lines.contains(&expected.to_string()), "{:?}\nmissing: {}", lines, expected);
        }
        let suggestions: Vec<&String> = lines
            .iter()
            .skip_while(|line| line.as_str() != "Suggestions")
            .collect();
        for expected in [
            "- Requests were denied 2 times: the agent is reaching for things the human does not want; say so in memory (`harness memory add --type feedback`).",
        ] {
            assert!(suggestions.contains(&&expected.to_string()), "{:?}\nmissing: {}", suggestions, expected);
        }
    }

    #[test]
    fn the_share_of_time_on_checks_counts_overlaps_once() {
        let (_dir, mut env) = sandbox("retro-share-");
        let mut log = |at: &str, kind: &str, took: i64| {
            env.set_more("HARNESS_NOW", at);
            journal::log(
                kind,
                None,
                vec![
                    ("duration_s", json!(took)),
                    ("exit_code", json!(0)),
                    ("label", json!("verify")),
                ],
            );
        };
        log("2026-06-08T09:50:00Z", "evidence", 600); // inside the turn
        log("2026-06-08T09:55:00Z", "evidence", 600); // half of it beside the one above
        assert!(
            !summarize(7, None)
                .unwrap()
                .iter()
                .any(|line| line.contains("Time on")),
            "no turn, no share"
        );
        log("2026-06-08T10:00:00Z", "turn", 3600);
        log("2026-06-08T11:00:00Z", "evidence", 1200); // the human's own, between turns
        let lines = summarize(7, None).unwrap();
        // 15 + 20 minutes of checks in 60 + 20 at work.
        assert!(
            lines.contains(&"Time on verification: 43% (35m of 1h20m at work)".to_string()),
            "{lines:?}"
        );
    }

    #[test]
    fn a_failing_project_gate_and_many_flagship_runs_get_advice() {
        let (_dir, _env) = sandbox("retro-advise-");
        for _ in 0..3 {
            journal::log(
                "evidence",
                None,
                vec![("exit_code", json!(1)), ("label", json!("verify"))],
            );
        }
        for _ in 0..5 {
            journal::log(
                "delegate",
                None,
                vec![("tier", json!("flagship")), ("duration_s", json!(120))],
            );
        }
        let lines = summarize(7, None).unwrap();
        assert!(
            lines.contains(&"Verification: 3 recorded run(s), 3 failed (verify ×3)".to_string()),
            "{:?}",
            lines
        );
        assert!(lines.contains(
            &"- The project gate failed 3 times: run the narrowest check that proves a change first, the full gate once at the end.".to_string()
        ));
        assert!(lines.contains(
            &"- Only 0% of delegated work went to the flash tier: keep the flagship for design, review and hard bugs.".to_string()
        ));
    }

    #[test]
    fn lessons_that_keep_coming_back_are_named_for_promotion() {
        let (_dir, _env) = sandbox("retro-lessons-");
        memory::learn("Forgot to push", memory::EVERYWHERE, "", "").unwrap();
        memory::learn("", memory::EVERYWHERE, "L-1", "").unwrap();
        let lines = summarize(7, None).unwrap();
        assert!(
            lines.contains(&"Lessons: 1 new, 1 recurred, 0 promoted to checks".to_string()),
            "{:?}",
            lines
        );
        assert!(lines.contains(
            &"- Lesson L-1 came back 2 times and is still prose. If the rule was not in front of whoever made the mistake, write it where the work starts (`AGENTS.md`, or the page that such work starts from). If it was, words did not hold: make it a check, `harness lesson promote L-1 --check \"<command that fails when it happens>\"`.".to_string()
        ));
    }

    #[test]
    fn the_window_and_the_project_narrow_what_counts() {
        let (dir, mut env) = sandbox("retro-scope-");
        env.set_more("HARNESS_NOW", "2026-05-25T09:00:00Z"); // 14 days before the retro
        journal::log(
            "evidence",
            None,
            vec![("exit_code", json!(0)), ("label", json!("old"))],
        );
        env.set_more("HARNESS_NOW", "2026-06-08T09:00:00Z");
        let project = project_in(&dir, "alpha", "alpha");
        journal::log(
            "evidence",
            Some(&project),
            vec![("exit_code", json!(0)), ("label", json!("verify"))],
        );
        journal::log(
            "evidence",
            None,
            vec![("exit_code", json!(0)), ("label", json!("free"))],
        );
        let lines = summarize(7, Some(&project)).unwrap();
        assert_eq!(lines[0], "Retro — last 7 day(s) — project alpha");
        assert!(
            lines.contains(&"Verification: 2 recorded run(s), 0 failed".to_string()),
            "the project's runs and the ones without a project both count: {:?}",
            lines
        );
        assert!(
            !lines.iter().any(|line| line.contains("old")),
            "an event from 14 days ago is out of the window: {:?}",
            lines
        );
    }

    #[test]
    fn another_projects_events_do_not_leak_into_one_projects_retro() {
        let (dir, _env) = sandbox("retro-leak-");
        let alpha = project_in(&dir, "alpha-repo", "alpha");
        let beta = project_in(&dir, "beta-repo", "beta");
        journal::log(
            "evidence",
            Some(&alpha),
            vec![("exit_code", json!(0)), ("label", json!("alpha-run"))],
        );
        journal::log(
            "evidence",
            Some(&beta),
            vec![("exit_code", json!(0)), ("label", json!("beta-run"))],
        );
        let lines = summarize(7, Some(&beta)).unwrap();
        assert!(
            lines.contains(&"Verification: 1 recorded run(s), 0 failed".to_string()),
            "{:?}",
            lines
        );
    }

    #[test]
    fn hygiene_reports_clean_when_no_bureaucracy_signals_exist() {
        let (dir, _env) = sandbox("retro-hygiene-clean-");
        let project = project_in(&dir, "clean-repo", "clean");
        let lines = hygiene(7, Some(&project)).unwrap();
        assert_eq!(lines[0], "Day-1 hygiene — last 7 day(s) — project clean");
        assert!(
            lines.iter().any(|line| line.starts_with("Clean —")),
            "{:?}",
            lines
        );
    }

    #[test]
    fn hygiene_flags_approvals_that_nobody_answers() {
        let (dir, mut env) = sandbox("retro-hygiene-idle-");
        let project = project_in(&dir, "idle-repo", "idle");
        let ask = |what: &str| {
            let (request, _) = crate::auth::file_request(
                Some(&project),
                "shared-change",
                what,
                what,
                "",
                "",
                "declared",
                "",
                "",
                "",
                "",
                "",
            )
            .unwrap();
            request["id"].as_str().unwrap().to_string()
        };
        let finding = |days: i64, project: Option<&Project>| {
            hygiene(days, project)
                .unwrap()
                .into_iter()
                .find(|line| line.contains("approval(s) asked for"))
        };
        env.set_more("HARNESS_NOW", "2026-06-03T09:00:00Z");
        ask("Merge PR 1");
        ask("Merge PR 1b");
        env.set_more("HARNESS_NOW", "2026-06-04T12:00:00Z");
        crate::auth::withdraw(&ask("Merge PR 1"), "opened a new PR instead").unwrap();
        ask("Merge PR 1");
        assert_eq!(
            finding(7, Some(&project)),
            None,
            "four are too few to judge"
        );
        env.set_more("HARNESS_NOW", "2026-06-08T12:00:00Z");
        ask("Merge PR 1");
        let told = finding(7, Some(&project)).expect("a finding");
        assert!(
            told.contains("5 approval(s) asked for in 7 day(s), 0 answered by the human"),
            "{told}"
        );
        assert!(told.contains("3 lapsed, 1 taken back, 1 waiting"), "{told}");
        assert!(
            told.contains("Filed 4 times in the same words: \"Merge PR 1\""),
            "{told}"
        );
        // The window counts, and so does the project.
        assert_eq!(finding(1, Some(&project)), None);
        assert_eq!(
            finding(7, Some(&project_in(&dir, "other-repo", "other"))),
            None
        );
        assert!(finding(7, None).is_some());
        assert!(!told.contains("project contract"), "{told}");
        // One answer in five is a queue that somebody works through, whatever became of the action since.
        let last = crate::auth::pending(Some(&project)).unwrap().remove(0);
        let last = last["id"].as_str().unwrap();
        crate::auth::decide(last, true, "tty", false, "", false, "").unwrap();
        crate::auth::withdraw(last, "the merge was not needed after all").unwrap();
        assert_eq!(finding(7, Some(&project)), None);
    }

    #[test]
    fn hygiene_asks_for_a_decision_once_a_waiver_has_been_renewed_often() {
        let (dir, mut env) = sandbox("retro-hygiene-renewals-");
        let project = project_in(&dir, "renew-repo", "renew");
        env.set_more("HARNESS_NOW", "2026-06-01T09:00:00Z");
        let mut task = tasks::create(
            &project.root,
            None,
            "Rotate the leaked key",
            "",
            "",
            None,
            true,
            &["Reviewed"],
            &[],
            &[],
            None,
        )
        .unwrap();
        // One waiver, renewed up to the limit: each renewal from the second carries the human's word.
        tasks::dod_waive_with(&mut task, "D1", "the sandbox is down", "2h", "", "gate", "")
            .unwrap();
        tasks::dod_waive_with(&mut task, "D1", "still down", "4h", "", "gate", "").unwrap();
        let renewal = |task: &mut tasks::Task, until: &str| {
            tasks::dod_waive_with(task, "D1", "still down", until, "", "gate", "the human").unwrap()
        };
        renewal(&mut task, "6h");
        let found = |lines: &[String]| {
            lines
                .iter()
                .any(|line| line.contains("has been waived and renewed"))
        };
        assert!(
            !found(&hygiene(7, Some(&project)).unwrap()),
            "two renewals is the human's call, not yet a finding"
        );
        renewal(&mut task, "8h");
        let lines = hygiene(7, Some(&project)).unwrap();
        let told = lines
            .iter()
            .find(|line| line.contains("has been waived and renewed"))
            .unwrap_or_else(|| panic!("{lines:?}"));
        for part in [
            "[process-theater]",
            "D1 on",
            "renewed 3 times",
            "first due back 2026-06-01T11:00:00Z",
            "harness dod rm D1 --why",
        ] {
            assert!(told.contains(part), "no {part:?} in: {told}");
        }
        // The same project reached by another spelling of its path is the same project. On macOS a
        // sandbox under /var/folders is also /private/var/folders, and comparing the two as strings
        // lost this finding there while every Linux run stayed green.
        let link = dir.path().join("renew-link");
        std::os::unix::fs::symlink(&project.root, &link).unwrap();
        assert!(
            found(&hygiene(7, Some(&Project::lenient(&link))).unwrap()),
            "the same project by another path"
        );
        // It is the standing state, not the window: an old renewal is still the thing to decide.
        env.set_more("HARNESS_NOW", "2027-06-01T09:00:00Z");
        assert!(
            found(&hygiene(7, Some(&project)).unwrap()),
            "a waiver renewed long ago still asks for the decision"
        );
        // Another project's board is not this one's finding.
        assert!(!found(
            &hygiene(7, Some(&project_in(&dir, "other-repo", "other"))).unwrap()
        ));
    }

    #[test]
    fn hygiene_flags_unpromoted_lessons_waiver_churn_and_maintenance_tax() {
        let (dir, _env) = sandbox("retro-hygiene-flags-");
        let project = project_in(&dir, "bloat-repo", "bloat");
        memory::learn("Forgotten check", "bloat", "", "").unwrap();
        memory::learn("", "bloat", "L-1", "").unwrap();
        for _ in 0..3 {
            journal::log("dod.waive", Some(&project), vec![]);
        }
        std::fs::write(project.root.join("AGENTS.md"), "x".repeat(13_000)).unwrap();
        let lines = hygiene(7, Some(&project)).unwrap();
        assert!(
            lines.iter().any(|line| line.contains("[learn-once]")),
            "{:?}",
            lines
        );
        assert!(
            lines.iter().any(|line| line.contains("[process-theater]")),
            "{:?}",
            lines
        );
        assert!(
            lines.iter().any(|line| line.contains("[maintenance-tax]")),
            "{:?}",
            lines
        );
    }
}
