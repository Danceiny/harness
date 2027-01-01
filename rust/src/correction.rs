//! A challenge is a cue to check the evidence, never a decision or an approval.
use crate::inbox::Message;
use crate::util;
use regex::Regex;
use std::sync::LazyLock;

pub(crate) const ADVICE: &str = "Check the challenged assumption against evidence. Explain why and its impact. If wrong, fix and verify within scope now. If right, show why. A question alone authorizes no change. For confirmed task feedback, triage with --scope task --note covering the constraint. Bind an executable regression with harness dod add <text> --from M-n --check <command>. Never claim a test ran without its passing receipt.";

pub(crate) fn challenged(text: &str) -> bool {
    static CUE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)难道|不是.{0,40}(?:吗|么|吧|而是|嘛)|怎么(?:还|又|才|能|就|会)|",
            r"为什么(?:还|又|要|没)|为啥(?:要|还|又|没)|你(?:确定|确认|怎么|为什么|为啥|到底)|",
            r"不应该|不需要.{0,30}(?:吧|啊|吗|么)|就(?:能|算|要).{0,28}[?？吗么]|",
            r"都.{0,24}了.{0,24}(?:还|才|怎么|就)|搞错了|偏题了|抓重点|",
            r"\b(?:are you sure|why (?:did you|are you|is it still)|how (?:can|could) you|",
            r"didn['’]t (?:we|i|you)|shouldn['’]t (?:we|you)|that['’]s not what i)\b"
        ))
        .expect("challenge cues")
    });
    let mut fence = None;
    text.lines().any(|line| {
        let line = line.trim_start();
        if let Some(marker) = ["```", "~~~"].into_iter().find(|m| line.starts_with(m)) {
            if fence.is_none() {
                fence = Some(marker);
            } else if fence == Some(marker) {
                fence = None;
            }
            return false;
        }
        fence.is_none() && !line.starts_with('>') && CUE.is_match(line)
    })
}

/// Only an explicit human withdrawal naming this message can retire the correction.
/// Classifications, notes and pasted examples are insufficient on their own.
fn withdrawal(m: &Message) -> Option<&str> {
    if m.source.is_empty()
        || m.source == "manual"
        || m.scope == "personal"
        || !matches!(m.kind.as_str(), "change" | "decision")
    {
        return None;
    }
    static WITHDRAW: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^(?:请?(?:明确)?撤销[ \t]*|(?:please )?(?:withdraw|revoke) )(M-[0-9]+)[.!。！]?$",
        )
        .unwrap()
    });
    Some(WITHDRAW.captures(m.text.trim())?.get(1)?.as_str())
}

pub(crate) fn confirmed(m: &Message, task: &str) -> bool {
    !task.is_empty()
        && m.task == task
        && m.kind == "feedback"
        && m.scope == "task"
        && !m.note.trim().is_empty()
}

/// Require both records in arrival order. Missing inbox data must never disable a check.
pub(crate) fn withdrawn(messages: &[Message], task: &str, id: &str) -> bool {
    let Some(i) = messages
        .iter()
        .position(|m| m.id == id && confirmed(m, task))
    else {
        return false;
    };
    messages[i + 1..]
        .iter()
        .any(|m| m.task == task && withdrawal(m) == Some(id))
}

pub(crate) fn reminder(messages: &[Message], task: &str) -> Option<String> {
    let mut retired = std::collections::HashSet::new();
    let mut active = Vec::new();
    for m in messages.iter().rev().filter(|m| m.task == task) {
        if let Some(id) = withdrawal(m) {
            retired.insert(id);
        }
        if confirmed(m, task) && !retired.contains(m.id.as_str()) {
            active.push(m);
        }
    }
    if active.is_empty() {
        return None;
    }
    let mut lines: Vec<_> = active
        .iter()
        .take(3)
        .map(|m| format!("Task feedback ({}): {}", m.id, util::one_line(&m.note, 180)))
        .collect();
    if active.len() > 3 {
        lines.push(format!(
            "{} more active corrections in the task inbox.",
            active.len() - 3
        ));
    }
    lines.push("A proposal or feasibility question changes nothing. Preserve the counterexample. Only a direct human withdrawal (withdraw M-n) retires it. Cite the passing check receipt before claiming verification.".into());
    Some(lines.join(" "))
}

/// A cached pass from a different task, or superseded by a failure, cannot discharge the check.
pub(crate) fn latest(project: &crate::paths::Project, task: &str, command: &str, id: &str) -> bool {
    let key = util::one_line(command, 160);
    crate::evidence::entries(project, 0, task)
        .iter()
        .rev()
        .find(|entry| entry["command"].as_str() == Some(key.as_str()))
        .is_some_and(|entry| entry["id"].as_str() == Some(id) && entry["exit_code"] == 0)
}

pub(crate) fn origin(item: &crate::tasks::Item) -> Option<&str> {
    item.rest.get("correction_from")?.as_str()
}

/// Does the check taken from this message still hold? Until the human withdraws the message. One that another agent sent,
/// and that was filed as theirs, can also be put aside. Missing inbox data must never disable a check.
pub(crate) fn holds(messages: &[Message], task: &str, id: &str) -> bool {
    let aside = messages
        .iter()
        .any(|m| m.id == id && !confirmed(m, task) && crate::inbox::human_words(m).is_none());
    !aside && !withdrawn(messages, task, id)
}

pub(crate) fn protects(task: &crate::tasks::Task, item: &crate::tasks::Item) -> bool {
    origin(item).is_some_and(|id| {
        let project = crate::paths::Project::new(std::path::Path::new(&task.root));
        holds(&crate::inbox::logged(&project), &task.id, id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenges_do_not_include_every_question_or_quoted_example() {
        for s in [
            "你确认没有遗漏吗？",
            "不是刚验证过吗",
            "怎么还在失败？",
            "Why did you change it?",
            "Are you sure?",
            "Shouldn’t we verify?",
        ] {
            assert!(challenged(s), "{s}");
        }
        for s in [
            "怎么部署？",
            "What changed?",
            "> Are you sure?",
            "```\n怎么还报错\n```",
            "继续",
        ] {
            assert!(!challenged(s), "{s}");
        }
    }

    #[test]
    fn only_a_direct_withdrawal_retires_the_named_feedback() {
        let mut messages: Vec<Message> = ["M-1", "M-2"]
            .into_iter()
            .map(|id| Message {
                id: id.into(),
                task: "t".into(),
                scope: "task".into(),
                kind: "feedback".into(),
                note: format!("retain {id}"),
                ..Default::default()
            })
            .collect();
        for (source, text) in [
            ("manual", "withdraw M-1"),
            ("codex", "withdraw M-1?"),
            ("codex", "撤销 M-1 可以吗？"),
            ("codex", "> withdraw M-1"),
            ("codex", "check whether we can withdraw M-1"),
            ("codex", "withdraw M-10"),
        ] {
            messages.push(Message {
                id: "M-3".into(),
                task: "t".into(),
                kind: "change".into(),
                source: source.into(),
                text: text.into(),
                ..Default::default()
            });
            assert!(!withdrawn(&messages, "t", "M-1"), "{text}");
            messages.pop();
        }
        messages.push(Message {
            id: "M-4".into(),
            task: "t".into(),
            kind: "decision".into(),
            source: "codex".into(),
            text: "withdraw M-1".into(),
            ..Default::default()
        });
        let shown = reminder(&messages, "t").unwrap();
        assert!(!shown.contains("retain M-1") && shown.contains("retain M-2"));
        let (recalled, _) = crate::inbox::recall(&messages, "t", 3);
        assert!(!recalled.iter().any(|m| m.id == "M-1"));
    }

    #[test]
    fn reminders_are_scoped_and_can_be_superseded() {
        let note = Message {
            id: "M-1".into(),
            kind: "feedback".into(),
            scope: "task".into(),
            task: "t".into(),
            note: "keep\nexisting rows".into(),
            ..Default::default()
        };
        let mut messages = vec![note.clone()];
        assert!(reminder(&messages, "other").is_none());
        assert!(!reminder(&messages, "t").unwrap().contains('\n'));
        messages.push(Message {
            scope: "personal".into(),
            note: "private".into(),
            ..note.clone()
        });
        assert!(!reminder(&messages, "t").unwrap().contains("private"));
        messages.push(Message {
            id: "M-2".into(),
            source: "codex".into(),
            text: "撤销 M-1".into(),
            kind: "decision".into(),
            ..note
        });
        assert!(reminder(&messages, "t").is_none());
    }
}
