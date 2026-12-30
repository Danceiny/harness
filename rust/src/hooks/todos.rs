//! A turn that ends on a list of what is still to do (#494). The agent is sent back to do it.
//! An item may stay only when its own line cites a record that shows somebody else has to move.
//! The hook reads records; it creates none, runs nothing and spends no grant.
use super::{auth, inbox, task_owned_by_session, Project, Task};
use crate::claims::{self, Leftover};
use crate::{paths, tasks, util};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::LazyLock;

/// What a turn remembers of a challenged list. Never the model's sentences.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Gap {
    since: String,
    task: String,
    count: usize,
    /// An existing task in another worktree, bound at the first refusal only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(super) linked: String,
    /// Tasks closed in the very second of the challenge: their closure answers nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    earlier: Vec<String>,
}

/// The refusal and how many items it holds open.
pub(super) struct Challenge {
    pub reason: String,
    pub open: usize,
}

/// The items of `message` this check holds: every labeled list, and unlabeled bullets only
/// beside a claim of an outcome (#41).
fn listed(message: &str) -> Vec<Leftover> {
    let mut items = claims::leftovers(message);
    if items.iter().any(|item| item.label == claims::UNLABELED)
        && claims::claims(message).is_empty()
    {
        items.retain(|item| item.label != claims::UNLABELED);
    }
    items
}

fn blocked(task: &Task) -> bool {
    task.state == "blocked"
        && task.blocked.as_ref().is_some_and(|block| {
            !block.why_human.trim().is_empty()
                && !block.ask.is_empty()
                && crate::asks::require_for_block(&task.id, &block.ask).is_ok()
        })
}

/// Whether `task` cannot move without somebody else: blocked on a sent ask, held by the human,
/// or waiting on a dependency that is.
fn waiting(task: &Task, all: &[Task], seen: &mut Vec<String>) -> bool {
    if seen.contains(&task.id) {
        return false;
    }
    seen.push(task.id.clone());
    match task.state.as_str() {
        "blocked" => blocked(task),
        "paused" if task.hold.is_some() => true,
        "queued" | "paused" => task
            .needs
            .iter()
            .filter_map(|id| all.iter().find(|other| &other.id == id))
            .any(|other| waiting(other, all, seen)),
        _ => false,
    }
}

fn cites(text: &str, id: &str) -> bool {
    let part = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    text.match_indices(id).any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(part)
            && !text[at + id.len()..].chars().next().is_some_and(part)
    })
}

fn field<'a>(request: &'a Value, name: &str) -> &'a str {
    request.get(name).and_then(Value::as_str).unwrap_or("")
}

/// The items no record of this checkout accounts for. One record accounts for one item.
fn unsettled(
    project: &Project,
    session: &str,
    task: Option<&Task>,
    linked: Option<&Task>,
    all: &[Task],
    items: Vec<Leftover>,
) -> (Vec<Leftover>, Vec<String>) {
    let requests = if items.iter().any(|item| item.text.contains("R-")) {
        // A request records a wait, never permission. Keep the checkout filter, but
        // look in the bound task's own checkout for work reported from a sibling.
        let source = linked.map(|task| Project::new(&task.root));
        auth::requests_for(
            Some(source.as_ref().unwrap_or(project)),
            &[auth::PENDING, "denied"],
        )
        .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut records: Vec<&str> = requests
        .iter()
        .filter(|request| {
            let owner = field(request, "task");
            if let Some(bound) = linked {
                let asker = field(request, "session");
                return owner == bound.id && (asker.is_empty() || asker == session);
            }
            (!owner.is_empty() && task.is_some_and(|t| t.id == owner))
                || (!session.is_empty() && field(request, "session") == session)
        })
        .map(|request| field(request, "id"))
        .filter(|id| !id.is_empty())
        .collect();
    records.extend(
        all.iter()
            .filter(|other| items.iter().any(|item| cites(&item.text, &other.id)))
            .filter(|other| waiting(other, all, &mut Vec::new()))
            .map(|other| other.id.as_str()),
    );
    let mut open = Vec::new();
    let mut spent: Vec<&str> = Vec::new();
    for item in items {
        match records.iter().position(|id| cites(&item.text, id)) {
            Some(at) => spent.push(records.swap_remove(at)),
            None => open.push(item),
        }
    }
    if open.len() == 1 && task.is_some_and(|t| blocked(t) && !spent.contains(&t.id.as_str())) {
        open.clear();
    }
    let waits = spent
        .into_iter()
        .filter(|id| id.starts_with("R-"))
        .map(str::to_owned)
        .collect();
    (open, waits)
}

/// A report can refer to work in a sibling checkout without taking it over.
/// This association is for proof only: it grants neither focus nor authority.
fn reporting_task(
    project: &Project,
    session: &str,
    turn_message: &str,
    spoken: Option<&inbox::Message>,
) -> Option<Task> {
    let m = spoken?;
    if session.is_empty()
        || m.session != session
        || turn_message.is_empty()
        || m.id != turn_message
        || !matches!(m.kind.as_str(), "change" | "task")
        || !m.task.starts_with("T-")
        || m.task.contains(['/', '\\', '\0'])
    {
        return None;
    }
    let t = tasks::load(&m.task).ok()?;
    let root = std::path::Path::new(&t.root);
    if t.id != m.task
        || t.state != "active"
        || !task_owned_by_session(&t, session)
        || !root.is_dir()
        || paths::checkout(root) == paths::checkout(&project.root)
        || paths::place(root) != paths::place(&project.root)
        || Project::new(root).id() != project.id()
    {
        return None;
    }
    Some(t)
}

/// A passing run made since the challenge, on the work this turn is about.
fn proven(
    project: &Project,
    session: &str,
    task: Option<&Task>,
    all: &[Task],
    gap: &Gap,
    linked: &str,
    message: &str,
) -> bool {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"E-[0-9]{8}-[0-9a-f]{6}").unwrap());
    ID.find_iter(message).take(8).any(|id| {
        let Ok(run) = crate::evidence::load_intact(project, id.as_str()) else {
            return false;
        };
        let ours = if !gap.linked.is_empty() {
            // Recheck the binding and owner. The reporting tree still has to match below.
            gap.linked == linked && run.task == linked && !run.head.is_empty()
        } else {
            run.task.is_empty()
                || run.task == gap.task
                || task.is_some_and(|t| t.id == run.task)
                || all.iter().any(|other| {
                    other.id == run.task
                        && other.created >= gap.since
                        && task_owned_by_session(other, session)
                })
        };
        ours && run.started >= gap.since
            && !run.timed_out
            && run.exit_code == 0
            && !matches!(run.command.trim(), "ls" | "git status")
            && !claims::proves_nothing(&run.command)
            && claims::stale(&run, project).is_none()
    })
}

/// A task of this session closed since the challenge.
fn closed(session: &str, all: &[Task], gap: &Gap) -> bool {
    all.iter().any(|other| {
        other.state == "done"
            && other
                .closed
                .as_deref()
                .is_some_and(|at| at >= gap.since.as_str())
            && !gap.earlier.contains(&other.id)
            && task_owned_by_session(other, session)
            && (other.id == gap.task || other.created >= gap.since)
    })
}

fn chinese(message: &str) -> bool {
    message.chars().any(|c| ('一'..='鿿').contains(&c))
}

fn refusal(open: &[Leftover], task: Option<&Task>, linked: &str, zh: bool) -> String {
    let mut lines: Vec<String> = open
        .iter()
        .take(8)
        .map(|item| format!("- {}", item.said))
        .collect();
    if open.len() > 8 {
        lines.push(format!("- … +{}", open.len() - 8));
    }
    let list = lines.join("\n");
    let active = task.is_some_and(|t| t.state == "active");
    let on = task
        .filter(|t| t.state == "active")
        .map_or(String::new(), |t| format!(" --task {}", t.id));
    let block = format!(
        "`harness ask add \"<need>\" --who \"<who>\"`, `harness ask send <id> --channel …`, `harness task block{on} --reason \"<fact>\" --need \"<need>\" --tried \"<tried>\" --why-human \"<why only they can>\" --ask <id>`"
    );
    let check;
    let record = if !linked.is_empty() {
        check = format!("`harness prove --task {linked} -- <command>`");
        check.as_str()
    } else if active {
        "`harness dod add \"<acceptance>\"`"
    } else if task.is_some() {
        "`harness task fork \"<title>\" --due <when> --dod \"<acceptance>\"` / `harness task new \"<title>\" --due <when> --dod \"<acceptance>\"`"
    } else {
        "`harness task new \"<title>\" --due <when> --dod \"<acceptance>\"`"
    };
    if zh {
        format!(
            "你的最后一条回复列出了还没做完的事项：\n{list}\n\
             在原请求的范围内现在就去做，不要等人来催。先记下：{record}，然后推进并用通过的证据编号（E-…）说明结果。\n\
             确实只能等人的事项：{block}，或引用待批的授权请求（R-…），把任务或请求编号写在该事项同一行。一条记录只对应一项，可直接开工的排队任务不算。\n\
             不要扩大权限，不要越过授权边界，也不要只改写措辞。"
        )
    } else {
        format!(
            "Your last message lists what is still left:\n{list}\n\
             Do it now, within the original request, instead of waiting to be asked. Record it with {record}, then carry it out and cite the passing evidence ID (E-…).\n\
             An item only somebody else can move: {block}, or cite the pending request (R-…). Put that task or request ID on the item's own line. One record covers one item; a queued task that could start now covers none.\n\
             Do not widen your authority, cross an approval boundary or merely rephrase."
        )
    }
}

fn unanswered(gap: &Gap, zh: bool) -> String {
    if zh {
        format!(
            "本轮先前列出的 {} 项待办还没有结果。把它们做完，并引用之后通过的证据编号（E-…）或用 `harness done` 关闭任务；只能等人的事项，在同一行引用对应的阻塞任务或授权请求编号。删掉清单或改写措辞不算完成。",
            gap.count
        )
    } else {
        format!(
            "The {} open item(s) listed earlier in this turn have no result yet. Finish them and cite a passing evidence ID (E-…) made since, or close the task with `harness done`. For an item only somebody else can move, cite its blocked task or request ID on the same line. Dropping or rephrasing the list does not finish it.",
            gap.count
        )
    }
}

/// Hold a stop that leaves work listed. `exempt` is the caller's own reason to stand down:
/// a detached session or a planning mode.
/// On success, share just the request IDs matched one-to-one to open actions.
pub(super) fn challenge(
    project: &Project,
    session: &str,
    turn_message: &str,
    task: Option<&Task>,
    message: &str,
    exempt: bool,
    prior: &mut Option<Gap>,
) -> Result<Vec<String>, Challenge> {
    let items = listed(message);
    if items.is_empty() && prior.is_none() {
        return Ok(Vec::new());
    }
    let spoken = inbox::messages(project)
        .into_iter()
        .rev()
        .find(|m| m.session == session);
    if exempt
        || spoken
            .as_ref()
            .is_some_and(|m| m.kind == "stop" || (m.kind == "question" && task.is_none()))
        || task.is_some_and(|t| matches!(t.state.as_str(), "paused" | "cancelled"))
    {
        *prior = None;
        return Ok(Vec::new());
    }
    let reporting = if task.is_none() {
        reporting_task(project, session, turn_message, spoken.as_ref())
            .filter(|t| prior.as_ref().is_none_or(|gap| gap.linked == t.id))
    } else {
        None
    };
    let linked = reporting.as_ref().map_or("", |t| t.id.as_str());
    let all: Vec<Task> = tasks::all_tasks()
        .unwrap_or_default()
        .into_iter()
        .filter(|other| {
            tasks::in_checkout(other, &project.root) || task.is_some_and(|t| t.id == other.id)
        })
        .collect();
    let zh = chinese(message);
    if items.is_empty() {
        let Some(gap) = prior.as_ref() else {
            return Ok(Vec::new());
        };
        if proven(project, session, task, &all, gap, linked, message) || closed(session, &all, gap)
        {
            *prior = None;
            return Ok(Vec::new());
        }
        return Err(Challenge {
            reason: unanswered(gap, zh),
            open: gap.count,
        });
    }
    let count = items.len();
    let (open, waits) = unsettled(project, session, task, reporting.as_ref(), &all, items);
    if open.is_empty() {
        // A shortened list of approvals cannot silently drop a previous obligation.
        if let Some(gap) = prior
            .as_ref()
            .filter(|gap| !waits.is_empty() && count < gap.count)
        {
            if !proven(project, session, task, &all, gap, linked, message) {
                return Err(Challenge {
                    reason: unanswered(gap, zh),
                    open: gap.count,
                });
            }
        }
        *prior = None;
        return Ok(waits);
    }
    let gap = prior.get_or_insert_with(|| {
        let since = util::iso(util::now());
        Gap {
            earlier: all
                .iter()
                .filter(|t| {
                    t.state == "done" && t.closed.as_deref().is_some_and(|at| at >= since.as_str())
                })
                .map(|t| t.id.clone())
                .collect(),
            since,
            linked: linked.to_string(),
            task: String::new(),
            count: open.len(),
        }
    });
    gap.count = open.len();
    if gap.task.is_empty() {
        if let Some(task) = task {
            gap.task = task.id.clone();
        }
    }
    Err(Challenge {
        reason: refusal(&open, task, &gap.linked, zh),
        open: open.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labeled_lists_count_alone_and_loose_bullets_only_beside_a_claim() {
        assert_eq!(listed("TODO\n1. 部署账单修复\n2. 重跑全量验证").len(), 2);
        assert_eq!(listed("Remaining:\n- Rerun the suite").len(), 1);
        assert!(listed("- The deploy is still pending").is_empty());
        assert_eq!(
            listed("All tests pass.\n- The deploy is still pending").len(),
            1
        );
        assert!(listed("No remaining items.").is_empty());
        assert!(listed("> TODO:\n> - Rerun the suite").is_empty());
        assert!(listed("TODO:\n- [x] Rerun the suite").is_empty());
    }

    #[test]
    fn an_id_is_cited_whole() {
        assert!(cites("wait (T-a-1)", "T-a-1"));
        assert!(cites("等待T-a-1。", "T-a-1"));
        assert!(!cites("wait T-a-1-2", "T-a-1"));
    }

    #[test]
    fn the_refusal_speaks_the_language_of_the_reply() {
        let items = listed("TODO:\n- Rerun the suite");
        assert!(refusal(&items, None, "", false).contains("lists what is still left"));
        assert!(refusal(&items, None, "", true).contains("现在就去做"));
        assert!(refusal(&items, None, "", false).contains("harness task new"));
    }
}
