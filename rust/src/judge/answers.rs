//! What was recommended when the human was asked, and what they said to it.
//!
//! An agent that waits for the human writes its recommendation down (`task block --recommend … --ask Q-…`), and
//! closes the ask with the message that answers it (`ask answer … --from M-…`). Both halves are on record without
//! another command. They are put side by side, in the human's own words: whether the answer agrees is not harness's to
//! say. Only a bare "go" is left out, because it teaches nothing that the finished work does not.
use std::collections::BTreeSet;

use regex::Regex;
use std::sync::LazyLock;

use crate::tasks::Task;
use crate::{asks, inbox, util};

pub struct Answered {
    pub task: String,
    pub at: String,
    pub recommended: String,
    /// The human's own words when `from` names their message, else the answer as an agent noted it.
    pub said: String,
    pub from: String,
}

impl Answered {
    pub fn line(&self) -> String {
        format!(
            "recommended \u{201c}{}\u{201d}; the answer: \u{201c}{}\u{201d} [{}]",
            util::one_line(&self.recommended, 120),
            util::one_line(&self.said, 240),
            self.source()
        )
    }

    /// Whose words these are.
    pub fn source(&self) -> &str {
        if self.from.is_empty() {
            "as an agent noted it"
        } else {
            &self.from
        }
    }
}

/// Whether a message says yes and nothing else.
fn is_bare_yes(text: &str) -> bool {
    static YES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)^(?:[\s[:punct:]，。！？、～…]|\b(?:go|ahead|ok|okay|yes|yep|yeah|sure|please|do|it|that|this|so|approved?|agreed?|fine|good|great|",
            r"sounds|looks|perfect|lgtm|proceed|continue|start|thanks|thank|you|now|with|and|then|i|to|me)\b|",
            r"按你(?:说|建议|推荐)的(?:来|做|办)?|没问题|就这样|同意|可以|好的|是的|开始|继续|去做|照做|批准|好|行|对|嗯|做|吧|啊|呀|了|就|的)*$"
        ))
        .expect("the words of a yes")
    });
    YES.is_match(text)
}

/// The message an answer rests on: the one it was given with, else the first one its text names (`M-2: go`).
fn message_of(answer: &asks::Answer) -> String {
    static NAMED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bM-\d+\b").expect("a message id"));
    if answer.from.is_empty() {
        NAMED
            .find(&answer.what)
            .map_or(String::new(), |id| id.as_str().to_string())
    } else {
        answer.from.clone()
    }
}

/// The recommendations of these tasks that were answered, in the order they were answered.
pub fn of(tasks: &[&Task]) -> Vec<Answered> {
    let mut found = Vec::new();
    for task in tasks {
        for ask in asks::load(&task.id).unwrap_or_default() {
            // What is done without an answer is a recommendation too.
            let recommended = if ask.recommend.is_empty() {
                ask.default
            } else {
                ask.recommend
            };
            let Some(answer) = ask.answer.filter(|_| !recommended.is_empty()) else {
                continue;
            };
            let from = message_of(&answer);
            found.push(Answered {
                task: task.id.clone(),
                at: answer.at,
                recommended,
                said: answer.what,
                from,
            });
        }
    }
    let messages = inbox::among(
        &found
            .iter()
            .map(|one| one.from.as_str())
            .collect::<BTreeSet<_>>(),
    );
    found.retain_mut(|one| {
        // A summary an agent wrote is not the human's word.
        match messages
            .iter()
            .find(|message| message.id == one.from && message.source != "manual")
        {
            Some(message) => one.said = message.text.clone(),
            None => one.from.clear(),
        }
        !is_bare_yes(&one.said)
    });
    found.sort_by(|a, b| a.at.cmp(&b.at));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_yes_with_anything_beside_it_is_kept() {
        for yes in [
            "Go.",
            "ok, go ahead",
            "Yes please, do it",
            "LGTM",
            "同意",
            "可以，开始做吧",
            "按你说的来",
            "好的。",
            "没问题，继续",
        ] {
            assert!(is_bare_yes(yes), "{yes}");
        }
        for more in [
            "No",
            "Go, but only the unpaid ones",
            "只要未付的",
            "可以，但先别动数据库",
            "ok with sqlite",
            "不同意",
            "不行",
            "do not do it",
            "不对",
        ] {
            assert!(!is_bare_yes(more), "{more}");
        }
    }
}
