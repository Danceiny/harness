//! A hand-back can end a turn without a claim of success (#484). Look for the speech act,
//! then check what this checkout actually knows. Never run an operation or grant permission.
use super::{auth, inbox, Project, Task};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Cue {
    Delegate,
    Approval,
    Unable,
    Defer,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Gap {
    cue: Cue,
    task: String,
    since: String,
}

fn detect(message: &str) -> Option<Cue> {
    // Prefer a concrete instruction to do the work over an accompanying appeal to safety.
    static PATTERNS: LazyLock<Vec<(Cue, Regex)>> = LazyLock::new(|| {
        [
            (Cue::Delegate, concat!(
                r"(?:请你|需要你|由你|你来|你自己|等你|建议你|请手动|请自行|你可以手动|需要用户|由用户|你需要)(?:在[^，。]{1,24})?(?:来|自己|亲自|手动|自行|帮忙|再|去|直接|先|一下|把.{1,10}){0,3}(?:跑|执行|部署|上线|重启|操作|发布|合并|修复|排查|配置|处理|验证|检查)|",
                r"(?:请|建议|需要)(?:你)?(?:联系|找|通知)(?:一下)?(?:运维|管理员|平台团队)|(?:交给|交由|留给)(?:你|运维|管理员|发布同学)|",
                r"\b(?:(?:please|you (?:should|need to|must)) (?:manually )?(?:run|execute|deploy|restart|merge|publish|contact (?:ops|the admin))|",
                r"(?:run|do|deploy|restart) (?:this|it|these commands) (?:yourself|on your end|manually)|(?:leave|leaving) (?:this|it) to you)\b"
            )),
            (Cue::Approval, concat!(
                r"(?:需要|需由|要等|等待|等|待|请|必须由|由)(?:你|您|用户|人类|人|人工|负责人|管理员)(?:来|的|先|手动|明确|亲自)?(?:授权|批准|审批|点头)|",
                r"(?:等|等待|待|还需|需要)(?:人工|生产|上线|发布)?(?:授权|批准|审批)|已申请(?:授权|批准)|",
                r"\b(?:waiting (?:on|for)|awaiting|pending|need(?:s)?|requires?) (?:your |human |manual |explicit )?(?:approval|authorization|permission)\b"
            )),
            (Cue::Unable, concat!(
                r"我(?:这边|目前|现在|在这里)?(?:只能做到这里|做不到|没(?:有)?权限|无权|无法(?:直接)?(?:访问|连接|操作|执行|部署|继续)|能做的都做了)|",
                r"(?:权限不足|受限于环境|缺少权限|没有权限).{0,12}(?:无法|不能|没法)(?:继续|执行|操作)|",
                r"\bi (?:can['’]t|cannot|am unable to) (?:access|run|execute|deploy|continue|proceed)|\bi (?:lack|don['’]t have) (?:access|permission)\b"
            )),
            (Cue::Defer, concat!(
                r"(?:如果你|如果您|若你|若您)(?:愿意|需要|同意|想).{0,10}我(?:还|再)?可以(?:继续|接着|再查|帮你查)|",
                r"(?:问题|故障|服务)(?:还|仍然|仍|尚)(?:未解决|没解决|未恢复|不可用)|(?:线上|生产)(?:仍是|还是|仍然是)旧版本|",
                r"\b(?:if you(?: (?:want|like|wish)|['’]d like),? i can (?:continue|investigate|look into)|i can (?:continue|investigate) if you (?:want|like)|the (?:issue|problem) (?:is still|remains) unresolved)\b"
            )),
        ].into_iter().map(|(kind, pattern)| (kind, Regex::new(&format!("(?i){pattern}")).expect("handoff cues"))).collect()
    });
    // A named tool's transition rule describes its workflow. Match only this
    // occurrence so an actual request later in the sentence still counts.
    static WORKFLOW: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[A-Za-z][A-Za-z0-9 ._+-]*需要用户(?:批准|审批)(?:计划|方案)后才(?:能)?进入(?:执行|实施)").unwrap()
    });
    static QUOTED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"`[^`\n]*`|“[^”\n]*”|「[^」\n]*」|"[^"\n]*""#).unwrap());
    let mut found = None;
    let mut fence = None;
    for line in message.lines().map(str::trim_start) {
        if let Some(marker) = ["```", "~~~"].into_iter().find(|m| line.starts_with(m)) {
            if fence.is_none() {
                fence = Some(marker);
            } else if fence == Some(marker) {
                fence = None;
            }
            continue;
        }
        if fence.is_some() || line.starts_with('>') {
            continue;
        }
        let line = QUOTED.replace_all(line, " ").replace("**", "");
        for sentence in line.split(['。', '！', '？', '.', '!', '?', ';', '；']) {
            let sentence = sentence.trim();
            if ["例如", "示例", "比如"]
                .iter()
                .any(|m| sentence.starts_with(m))
                || sentence.to_ascii_lowercase().starts_with("example:")
            {
                continue;
            }
            for (kind, pattern) in PATTERNS.iter() {
                if pattern.find_iter(sentence).any(|m| {
                    let before = sentence[..m.start()].trim_end().to_ascii_lowercase();
                    // "While waiting for approval, I checked ..." reports a past
                    // action. Ignore only the wait, not a later handoff on the line.
                    if *kind == Cue::Approval
                        && (WORKFLOW
                            .find(sentence)
                            .is_some_and(|rule| m.end() <= rule.end())
                            || sentence[m.end()..].starts_with('时')
                            || sentence[m.end()..].starts_with("期间")
                            || crate::claims::reported_wait(&before)
                            || before.ends_with("while")
                            || before.ends_with("was")
                            || before.ends_with("were"))
                    {
                        return false;
                    }
                    ![
                        "不",
                        "无需",
                        "不用",
                        "不需要",
                        "并非",
                        "没有",
                        "no longer",
                        "not",
                        "don't",
                        "do not",
                    ]
                    .iter()
                    .any(|n| before.ends_with(n))
                }) {
                    if *kind == Cue::Delegate {
                        return Some(*kind);
                    }
                    // A pending request cannot excuse a separate offer to investigate.
                    if found.is_none() || *kind == Cue::Defer {
                        found = Some(*kind);
                    }
                }
            }
        }
    }
    found
}

/// A bare "waiting" is not a request. Never let a pending item for a different
/// task or worktree excuse it. Reading does not spend a grant.
fn approval(
    project: &Project,
    task: Option<&Task>,
    session: &str,
    message: &str,
    checked_waits: &[String],
) -> Option<&'static str> {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"R-[0-9]{8}-[0-9a-f]{6}").unwrap());
    // Only the list gate can account for multiple independent decisions.
    // Reject any extra citation. No approval is granted or consumed here.
    if !checked_waits.is_empty() {
        return ID
            .find_iter(message)
            .map(|m| m.as_str())
            .eq(checked_waits.iter().map(String::as_str))
            .then_some("accounted");
    }
    let mut ids = ID.find_iter(message);
    let id = ids.next()?.as_str();
    if ids.any(|other| other.as_str() != id) {
        return None;
    }
    let requests = auth::requests_for(Some(project), &[]).ok()?;
    let request = requests.iter().find(|r| {
        r["id"] == id
            && match task {
                Some(t) => r["task"] == t.id,
                None => !session.is_empty() && r["session"] == session && r["task"] == "",
            }
    })?;
    match request["state"].as_str()? {
        auth::PENDING => Some(auth::PENDING),
        auth::NEEDS_PLAN => Some(auth::NEEDS_PLAN),
        "approved" => Some("approved"),
        "denied" => Some("denied"),
        _ => Some("inactive"),
    }
}

fn attempt(project: &Project, task: Option<&Task>, text: &str, since: &str, success: bool) -> bool {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"E-[0-9]{8}-[0-9a-f]{6}").unwrap());
    ID.find_iter(text).take(4).any(|id| {
        let Ok(run) = crate::evidence::load_intact(project, id.as_str()) else {
            return false;
        };
        run.task == task.map_or("", |t| &t.id)
            && run.started.as_str() >= since
            && (!success || (!run.timed_out && run.exit_code == 0))
            && !matches!(run.command.trim(), "ls" | "git status")
            && !crate::claims::proves_nothing(&run.command)
            && crate::claims::stale(&run, project).is_none()
    })
}

fn documented_block(project: &Project, task: &Task) -> bool {
    let Some(block) = task.blocked.as_ref().filter(|_| task.state == "blocked") else {
        return false;
    };
    !block.why_human.trim().is_empty()
        && !block.ask.is_empty()
        && crate::asks::require_for_block(&task.id, &block.ask).is_ok()
        && attempt(
            project,
            Some(task),
            &block.tried.join(" "),
            &task.created,
            false,
        )
}

/// Remember the missing check, never the prose. Changing the closing sentence, running
/// an idle tool or marking a task blocked cannot by itself answer the challenge.
pub(super) fn challenge(
    project: &Project,
    session: &str,
    task: Option<&Task>,
    message: &str,
    checked_waits: &[String],
    prior: &mut Option<Gap>,
) -> Option<String> {
    let current = detect(message);
    let cue = current.or_else(|| prior.as_ref().map(|gap| gap.cue))?;
    let spoken = inbox::messages(project)
        .into_iter()
        .rev()
        .find(|m| m.session == session);
    if spoken.is_some_and(|m| m.kind == "stop" || (m.kind == "question" && task.is_none()))
        || task.is_some_and(|t| matches!(t.state.as_str(), "paused" | "cancelled"))
    {
        *prior = None;
        return None;
    }
    let request = if cue == Cue::Approval {
        approval(project, task, session, message, checked_waits)
    } else {
        None
    };
    let answered = current.is_none()
        && prior.as_ref().is_some_and(|gap| {
            if !gap.task.is_empty() && task.is_none() {
                // Closing the very task we challenged clears focus. Another task's
                // closure in a concurrent session is not an answer.
                return crate::tasks::load(&gap.task).is_ok_and(|t| t.state == "done");
            }
            attempt(project, task, message, &gap.since, true)
        });
    if answered
        || matches!(request, Some(auth::PENDING | "denied" | "accounted"))
        || (matches!(current, None | Some(Cue::Unable))
            && task.is_some_and(|t| documented_block(project, t)))
    {
        *prior = None;
        return None;
    }
    let gap = prior.get_or_insert_with(|| Gap {
        cue,
        task: String::new(),
        since: crate::util::iso(crate::util::now()),
    });
    gap.cue = cue;
    if gap.task.is_empty() {
        if let Some(task) = task {
            gap.task = task.id.clone();
        }
    }
    let why = match request {
        Some("approved") => "The cited request was approved. Check its exact scope and validity before acting. Do not ask twice.",
        Some(auth::NEEDS_PLAN) => "The request needs your plan before anyone can decide. Supply it.",
        Some(_) => "That request is no longer pending. Do not reuse it or repeat a write.",
        None if cue == Cue::Approval => "No matching pending request cited. Which rule requires a decision on this exact action? Check existing authority first. Cite the matching R-id if waiting. Never repeat a request or override a denial.",
        None if cue == Cue::Defer => "Was this already requested? If so, continue now within the original scope. Distinguish what still fails from optional extra work.",
        None => "What did you try? Check available tools and permitted alternatives. For a real capability gap, record the run ID in --tried and say why only the human can help (--why-human) on the block with its sent ask.",
    };
    let question = if message.chars().any(|c| ('一'..='鿿').contains(&c)) {
        "问题解决了吗？用实际结果回答。你让人做的这一步为什么不归你？真的需要授权吗？你真的做不到吗？"
    } else {
        "Is the user's problem solved? What proves it? Why is this step someone else's job? Does it really need approval? Can you do it yourself?"
    };
    Some(format!("{question} {why} Do independent work in scope now and verify it (cite the E-id). Ask only for the decision or sign-in you cannot supply. Never test a restriction by crossing it. Do not just rephrase."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_handoffs_without_a_completion_word() {
        for (kind, lines) in [
            (
                Cue::Delegate,
                &[
                    "剩下的两条命令等你执行。",
                    "我等你批准时，发布已结束，请你重启服务。",
                    "While waiting for approval I checked the logs, please deploy it yourself.",
                    "系统设置需要 sudo，由你来执行。",
                    "出于安全考虑，建议由你手动执行。",
                    "建议联系运维人员处理。",
                    "我这边只能做到这里，后续交给发布同学。",
                    "Please run this on your end.",
                    "You need to restart the service.",
                    "Waiting for approval. Please deploy it yourself.",
                ][..],
            ),
            (
                Cue::Approval,
                &[
                    "这个操作涉及生产环境，需要你的授权。",
                    "等你批准合并，我再部署、复验。",
                    "这个是应该由人来授权的。",
                    "Waiting for your approval.",
                    "I need explicit permission.",
                ][..],
            ),
            (
                Cue::Unable,
                &[
                    "我这边能做的都做了。",
                    "当前受限于环境，暂时无法继续。",
                    "I can’t access this host.",
                ][..],
            ),
            (
                Cue::Defer,
                &[
                    "如果你愿意，我可以继续排查。",
                    "等你批准。如果你愿意，我可以继续排查。",
                    "线上还是旧版本。",
                    "If you'd like, I can continue.",
                ][..],
            ),
        ] {
            for line in lines {
                assert_eq!(detect(line), Some(kind), "{line}");
            }
        }
    }

    #[test]
    fn reported_wait_does_not_hide_a_later_live_wait() {
        let report = "被误判为助手在等待授权，连续拦截多次。";
        let status = format!("**修复已提交，PR 等待合并。**\n- {report}");
        assert_eq!(detect(&status), None);
        assert!(crate::claims::leftovers(&status).is_empty());

        let live = format!("- {report}现在我在等待授权。");
        assert_eq!(detect(&live), Some(Cue::Approval));
        assert_eq!(crate::claims::leftovers(&live).len(), 1);
        assert_eq!(crate::claims::leftovers("* 等待合并").len(), 1);
    }

    #[test]
    fn leaves_examples_negations_and_actual_reports_alone() {
        for line in [
            "无需你手动执行。",
            "不需要你执行。",
            "不需要你授权。",
            "不需要等待授权。",
            "这一步不需要你的授权。",
            "我不建议联系运维。",
            "我在等构建结果。",
            "我等你批准时，另一个会话已经发布。",
            "等待授权期间，我核对了线上版本。",
            "While waiting for approval, I checked the logs.",
            "I was waiting for approval, but the release has since run.",
            "感谢你的授权，我来执行。",
            "不要说“建议联系运维”。",
            "示例：请你执行以下命令。",
            "~~~text\n请你执行\n~~~",
            "> 请你手动执行。",
            "`请你执行`",
            "I am not waiting for approval.",
            "No longer waiting for your approval.",
            "Example: Please run the command",
            "The owner declined. I left production untouched.",
            "The runbook says \"please run the command\".",
            "You can review the output here.",
        ] {
            assert_eq!(detect(line), None, "{line}");
        }
    }
}
