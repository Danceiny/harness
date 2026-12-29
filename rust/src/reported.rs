//! What the human's own words say about the work, where the title an agent gives it does not.
//!
//! "The count is wrong, please fix it" becomes "Count orders regardless of capitals", and nothing asked of a defect is
//! asked any more. So the message a task comes from is read once, when it is tied to the task. A defect is put on the
//! task with the message it is reported in. Harm that is going on is only pointed at: whether it is an incident is for
//! whoever reads the message to say.
use std::sync::LazyLock;

use regex::Regex;

use crate::fundamentals;
use crate::inbox::Message;
use crate::tasks::{self, Task};
use crate::util::Result;

/// A longer message is a specification, and has any word in it somewhere.
const SHORT: usize = 600;

fn words(pattern: &str) -> Regex {
    Regex::new(pattern).expect("words of a report")
}

/// The text without what it says must not happen: "make sure nothing crashes" reports no crash.
fn stated(text: &str) -> String {
    static DENIED: LazyLock<Regex> = LazyLock::new(|| {
        words(concat!(
            r"(?i)\b(?:nothing|not|never|no|without|avoid(?:s|ing)?|prevents?|don['’]t|doesn['’]t|won['’]t|shouldn['’]t|if|in case|what)\b[^.,;:!?\n]{0,40}|",
            r"(?:不要|不会|不能|没有|避免|防止|以免|如果|万一)[^，。；！？\n]{0,14}"
        ))
    });
    DENIED.replace_all(text, " ").into_owned()
}

/// Whether the message reports that something does not do what it should.
pub(crate) fn defect(text: &str) -> bool {
    static CANNOT: LazyLock<Regex> = LazyLock::new(|| {
        words(
            r"(?i)\b(?:does|do|did)(?:n['’]t| not) work\b|\bno longer works?\b|\bstopped working\b|不能用了|用不了|打不开|没反应|不工作|不生效|不对(?:[，。！,.!]|$|了)",
        )
    });
    static WRONG: LazyLock<Regex> = LazyLock::new(|| {
        words(concat!(
            r"(?i)\b(?:is|are|was|were|goes|comes out|shows?) (?:\w+ )?wrong\b|\bbroken\b|\bcrash(?:es|ed|ing)\b|\bbugs?\b|\bregression\b|\bfix (?:it|this|that)\b|",
            r"报错|出错|崩溃|崩了|挂了|算错|错了|有问题|修复|修一下|缺陷|故障"
        ))
    });
    text.chars().count() <= SHORT
        && !fundamentals::says_small(text)
        && (CANNOT.is_match(text) || WRONG.is_match(&stated(text)))
}

/// Whether the message sounds as if people are harmed while it is read.
pub(crate) fn harm_now(text: &str) -> bool {
    static NOBODY: LazyLock<Regex> = LazyLock::new(|| {
        words(concat!(
            r"(?i)\b(?:(?:nobody|no one) can|(?:users|customers|everyone|everybody|people) (?:can['’]t|cannot|can not|are unable to)) (?:\w+ )?(?:open|log ?in|sign in|pay|order|buy|check ?out|work|use|reach|access)\b|",
            r"(?:用户|客户|大家|所有人|全公司|线上).{0,12}(?:打不开|用不了|进不去|登不上|付不了|下不了单)"
        ))
    });
    static NOW: LazyLock<Regex> = LazyLock::new(|| {
        words(concat!(
            r"(?i)\b(?:is|are|been|went|goes|still|site|page|service|system|server|production|prod) down\b|\boutage\b|",
            r"\b(?:crash|fail)(?:s|es|ing|ed)? for (?:every(?:body|one)|all|\d+ ?%|many|(?:the )?(?:users|customers|whole))|\b(?:losing|lost) (?:money|orders|data)\b|",
            r"宕机|全挂|全崩|(?:线上|生产|网站|服务|系统).{0,8}(?:挂了|崩了|挂掉|报错|故障)|正在丢(?:数据|单|钱)"
        ))
    });
    text.chars().count() <= SHORT && (NOBODY.is_match(text) || NOW.is_match(&stated(text)))
}

/// Read the message a task comes from: keep the defect it reports, and say in one line what is asked of such work
/// before anything is changed. Nothing when it reports nothing.
pub fn hear(task: &mut Task, message: &Message) -> Result<Option<String>> {
    if fundamentals::is_incident(task) {
        return Ok(None);
    }
    if task.defect.is_empty() && defect(&message.text) {
        task.defect = message.id.clone();
        tasks::note(task, &format!("{} reports a defect", message.id));
        tasks::save(task)?;
    }
    if harm_now(&message.text) {
        return Ok(Some(format!(
            "{} sounds as if people are harmed by it now. If they are: `harness task edit -t {} --severity incident --severity-evidence \"<what shows it>\"`. \
             Save what shows it (`harness prove -- <the command that fails>`), stop the harm, then the timeline, the cause and what is only temporary: `harness playbook incident`",
            message.id, task.id
        )));
    }
    Ok((!task.defect.is_empty()).then(|| first(task)))
}

/// What a defect is asked first, while it can still be seen.
pub fn first(task: &Task) -> String {
    let who = if task.defect.is_empty() {
        "This fixes a defect"
    } else {
        &format!("{} reports a defect", task.defect)
    };
    format!("{who}. Before you change it, run what shows it: `harness prove -- <the command that fails>`, and the same command after the fix")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_is_told_from_a_wish_and_from_a_warning() {
        for text in [
            "On the unpaid page the count is wrong for customers with capitals. Please fix it when you get to it.",
            "The export doesn't work any more", "the page crashes when a name is empty", "The total comes out wrong",
            "导出报错了，看一下", "订单总数不对，修一下", "登录页打不开", "金额算错了",
        ] {
            assert!(defect(text), "{text}");
        }
        for text in [
            "Let the office mark an order as paid. Two people doing it at once would need locking, leave that for later.",
            "Add an export, and make sure nothing is broken by it", "Orders need a currency, old ones are all euros.",
            "Don't let it crash when the file is empty; add the import", "Handle the case what goes wrong in the wording", "The wording is wrong",
            "加一个导出功能，不要报错", "把首页文案改了，现在的错了", "The price is fixed at ten euros, show it", "下周上线瑞士，订单要带币种",
        ] {
            assert!(!defect(text), "{text}");
        }
        assert!(!defect(&format!(
            "{} it is broken",
            "a long specification ".repeat(40)
        )));
    }

    #[test]
    fn harm_that_is_going_on_is_told_from_a_defect_that_can_wait() {
        for text in [
            "The page of unpaid orders has been down for the whole office since 9, it crashes for everybody.", "Checkout is down!", "Nobody can log in",
            "Customers cannot pay since the release", "refunds are failing for 40% of users", "线上服务挂了", "用户都登不上了，快看", "网站宕机了",
        ] {
            assert!(harm_now(text), "{text}");
        }
        for text in [
            "The count is wrong for customers typed with capitals",
            "Write it down in the README",
            "Break it down into parts",
            "if the server is down, retry",
            "Add a page that says the service is not down",
            "People can order by date in the list?",
            "登录页的颜色不对",
        ] {
            assert!(!harm_now(text), "{text}");
        }
    }
}
