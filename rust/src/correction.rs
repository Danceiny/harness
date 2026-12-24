//! A challenge is a cue to check the evidence, never a decision or an approval.
use crate::inbox::Message;
use crate::util;
use regex::Regex;
use std::sync::LazyLock;

pub(crate) const ADVICE: &str = "Check the challenged assumption against evidence. Explain why and its impact. If wrong, fix and verify within scope now. If right, show why. A question alone authorizes no change. For confirmed task feedback, triage with --scope task --note covering the constraint and a regression check.";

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

/// Surface only a triaged note. Later changes, decisions or stops retire the hint.
/// No separate ledger and no replay of the user's raw message.
pub(crate) fn reminder(messages: &[Message], task: &str) -> Option<String> {
    let last = messages.iter().rev().find(|m| {
        !task.is_empty()
            && m.task == task
            && matches!(m.kind.as_str(), "feedback" | "change" | "decision" | "stop")
            && m.scope != "personal"
    })?;
    if last.kind != "feedback" || last.scope != "task" || last.note.trim().is_empty() {
        return None;
    }
    Some(format!(
        "Task feedback ({}). Recheck if still applicable: {}",
        last.id,
        util::one_line(&last.note, 180)
    ))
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
    fn reminders_are_scoped_and_can_be_superseded() {
        let note = Message {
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
            kind: "decision".into(),
            ..note
        });
        assert!(reminder(&messages, "t").is_none());
    }
}
