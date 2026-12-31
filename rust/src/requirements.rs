//! From what was asked to what was accepted: the questions somebody else decides, the requirement
//! that changed after it was signed off, words that say no, and one page that shows it all.
//!
//! There is no requirement record of its own. The task holds the goal and the acceptance items, its
//! handoff the scope, its asks the questions and who answered them, the inbox what the human changed.
//! This module reads them together. It matches words, it does not understand them: it can show that a
//! sentence says "not tested" about the same thing, not that a sentence saying "fine" is true.
use std::sync::OnceLock;

use regex::Regex;

use crate::asks::{self, Ask};
use crate::handoff;
use crate::inbox::{self, Message};
use crate::paths;
use crate::tasks::Task;
use crate::util::{self, Result};

/// The handoff section that says who a change is for, how one sees it worked, and what it leaves out.
pub const SCOPE: &str = "## Scope";

// --- words that say no -------------------------------------------------------------------------------

fn pattern(cell: &'static OnceLock<Regex>, text: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(text).expect("a requirements pattern compiles"))
}

/// Whether a clause says that something is untested or wrong.
fn is_denial(clause: &str) -> bool {
    static FINE: OnceLock<Regex> = OnceLock::new();
    static NO: OnceLock<Regex> = OnceLock::new();
    static BROKE: OnceLock<Regex> = OnceLock::new();
    static HOLDS: OnceLock<Regex> = OnceLock::new();
    // "no problems", 没问题: a yes that carries the words of a no.
    let fine = pattern(
        &FINE,
        r"(?i)没有?(?:任何|发现|看到|再|出现|什么)*(?:问题|失败|报错|异常|bug)|不会(?:失败|报错)|\b(?:no|nothing|without|zero|0)\s+(?:\w+\s+)?(?:wrong|broken|fail\w*|problems?|issues?|errors?)\b",
    );
    let clause = fine.replace_all(clause, " ");
    let no = pattern(
        &NO,
        r"(?i)没有?(?:测|试|验|做|跑|过|好|通过|确认|覆盖)|未(?:测|验|通过|完成|确认|覆盖)|不(?:行|对|通过|能用|符合)|还(?:没|未|不)|有(?:问题|bug)|\b(?:not|never|\w+n['’]t)\s+(?:\w+\s+){0,2}?(?:tested|checked|verified|tried|covered|work(?:ing|s)?|pass(?:ed|ing)?|done|ok|okay|right|correct|ready|confirmed)\b|\b(?:untested|unverified|broken|wrong)\b",
    );
    let broke = pattern(&BROKE, r"(?i)失败|报错|\bfail(?:s|ed|ing|ures?)?\b");
    let holds = pattern(
        &HOLDS,
        r"(?i)通过|正常|可以|没事|\b(?:pass(?:es|ed)?|ok|okay|works?|handled|fixed)\b",
    );
    no.is_match(&clause) || (broke.is_match(&clause) && !holds.is_match(&clause))
}

/// What a clause is about: runs of two Chinese characters, and English words that carry meaning.
pub(crate) fn subjects(text: &str) -> std::collections::BTreeSet<String> {
    const COMMON: [&str; 22] = [
        "that", "this", "with", "when", "then", "test", "tests", "tested", "work", "works",
        "working", "pass", "passes", "passed", "checked", "verified", "have", "been", "does",
        "from", "into", "ready",
    ];
    let mut out = std::collections::BTreeSet::new();
    let (mut word, mut last) = (String::new(), None);
    for ch in text.to_lowercase().chars().chain([' ']) {
        let cjk = ('\u{4e00}'..='\u{9fff}').contains(&ch);
        if ch.is_ascii_alphanumeric() {
            word.push(ch);
        } else if !word.is_empty() {
            let one = std::mem::take(&mut word);
            if one.len() >= 4 && !COMMON.contains(&one.as_str()) {
                out.insert(one);
            }
        }
        if let (true, Some(before)) = (cjk, last) {
            out.insert([before, ch].iter().collect());
        }
        last = cjk.then_some(ch);
    }
    out
}

/// The clause of a message that says no, and whether it is about `item`. One about the item is preferred.
pub fn denial(message: &str, item: &str) -> Option<(String, bool)> {
    let about = subjects(item);
    let mut found = None;
    for clause in message.split(['。', '！', '？', '；', '，', '\n', ';', '!', '?', ',']) {
        for clause in clause.split(". ") {
            if !is_denial(clause) {
                continue;
            }
            let quoted = util::one_line(clause, 120);
            if subjects(clause).intersection(&about).next().is_some() {
                return Some((quoted, true));
            }
            found.get_or_insert((quoted, false));
        }
    }
    found
}

// --- what changed after the sign-off -------------------------------------------------------------------

/// The human's messages that changed what this task must do, oldest first.
pub fn changes(task: &Task) -> Vec<Message> {
    let mut found: Vec<Message> = inbox::for_task_in(&paths::home(), &task.id)
        .into_iter()
        .filter(|message| message.kind == "change")
        .collect();
    found.sort_by(|a, b| a.at.cmp(&b.at));
    found
}

/// The change that came after an item was signed off at `at`, as the gate names it.
pub fn changed_since(at: &str, changes: &[Message]) -> Option<String> {
    let signed = util::parse_iso(at).ok()?;
    let last = changes
        .iter()
        .rfind(|message| util::parse_iso(&message.at).is_ok_and(|said| said > signed))?;
    Some(format!("{}: “{}”", last.id, util::one_line(&last.text, 80)))
}

// --- one page ----------------------------------------------------------------------------------------

/// Who answered, and in which message.
fn answered(ask: &Ask) -> Option<String> {
    let answer = ask.answer.as_ref()?;
    let from = if answer.from.is_empty() {
        String::new()
    } else {
        format!(", {}", answer.from)
    };
    Some(format!(
        "{} → {} ({}{}, {})",
        ask.what,
        answer.what,
        ask.who,
        from,
        answer.at.get(..10).unwrap_or("")
    ))
}

/// A question nobody answered, with what is done meanwhile.
fn assumed(ask: &Ask) -> Option<String> {
    (!ask.default.is_empty() && matches!(ask.status.as_str(), asks::DRAFT | asks::ASKED)).then(
        || {
            format!(
                "{} → {} ({} has not answered, {})",
                ask.what, ask.default, ask.who, ask.id
            )
        },
    )
}

/// The answered question that records a decision for this task.
pub fn decided(task: &Task) -> Option<String> {
    let asks = asks::load(&task.id).ok()?;
    asks.into_iter()
        .find(|ask| !ask.default.is_empty() && ask.answer.is_some())
        .map(|ask| ask.id)
}

/// What was assumed because nobody answered.
pub fn assumptions(task: &Task) -> Vec<String> {
    asks::load(&task.id)
        .unwrap_or_default()
        .iter()
        .filter_map(assumed)
        .collect()
}

/// What was decided, assumed and changed, for a report.
pub fn record(task: &Task) -> Vec<String> {
    let asks = asks::load(&task.id).unwrap_or_default();
    let decided = asks
        .iter()
        .filter(|ask| !ask.default.is_empty())
        .filter_map(answered)
        .map(|line| format!("Decided: {}", line));
    let open = asks
        .iter()
        .filter_map(assumed)
        .map(|line| format!("Assumed: {}", line));
    let changed = changes(task).into_iter().map(|message| {
        format!(
            "Changed: {} — {}",
            message.id,
            util::one_line(&message.text, 120)
        )
    });
    decided.chain(open).chain(changed).collect()
}

/// Questions sent and not answered that hold the work up, a line each.
pub fn waiting(task: &Task) -> Vec<String> {
    let asks = asks::load(&task.id).unwrap_or_default();
    asks.iter()
        .filter(|ask| ask.default.is_empty() && ask.status == asks::ASKED)
        .map(|ask| format!("Waiting for {}: {} ({})", ask.who, ask.what, ask.id))
        .collect()
}

/// The requirement on one page, from the records, ending with what nobody has said yet.
pub fn card(task: &Task) -> Result<String> {
    let mut lines = vec![format!("# {} ({})", task.title, task.id)];
    let mut missing = Vec::new();
    if task.goal.is_empty() {
        missing.push("Why this is wanted: `harness task edit --goal \"…\"`".to_string());
    } else {
        lines.push(format!("\n{}", task.goal));
    }
    match handoff::section_excerpt(task, SCOPE) {
        Some(scope) => lines.push(format!("\n{}\n{}", SCOPE, scope)),
        None => missing.push(format!(
            "Who it is for, what shows it worked, and what is left out: `{}` in the handoff",
            SCOPE
        )),
    }
    lines.push("\n## Done means".to_string());
    for item in &task.dod {
        lines.push(format!("- {} [{}] {}", item.id, item.status, item.text));
    }
    if task.dod.is_empty() {
        missing.push("What must be true at the end: `harness dod add \"…\"`".to_string());
    }
    let asks = asks::load(&task.id)?;
    let mut section = |title: &str, found: Vec<String>| {
        if !found.is_empty() {
            lines.push(format!("\n## {}", title));
            lines.extend(found.into_iter().map(|line| format!("- {}", line)));
        }
    };
    section("Decided", asks.iter().filter_map(answered).collect());
    section(
        "Open questions, and what is done meanwhile",
        asks.iter().filter_map(assumed).collect(),
    );
    let waiting = |ask: &&Ask| {
        ask.default.is_empty() && matches!(ask.status.as_str(), asks::DRAFT | asks::ASKED)
    };
    section(
        "Waiting on others",
        asks.iter()
            .filter(waiting)
            .map(|ask| format!("{} ({}, {})", ask.what, ask.who, ask.id))
            .collect(),
    );
    let changed = changes(task).into_iter().map(|message| {
        format!(
            "{} {} — {}",
            message.at.get(..10).unwrap_or(""),
            message.id,
            util::one_line(&message.text, 160)
        )
    });
    section("Changed since", changed.collect());
    section("Nobody has said yet", missing);
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_no_is_told_from_a_yes_that_carries_its_words() {
        for no in [
            "满减没测",
            "这个还没好",
            "测过了但有问题",
            "回滚失败",
            "不行，重做",
            "not tested yet",
            "the refund isn't working",
            "It hasn't been fully verified",
            "refund fails",
            "still broken",
        ] {
            assert!(denial(no, "x").is_some(), "{}", no);
        }
        for yes in [
            "没问题",
            "没有问题，可以上",
            "没发现任何问题",
            "失败场景也通过了",
            "测过了，都正常",
            "no issues found",
            "nothing broken",
            "failed payments are handled",
            "looks good, ship it",
            "0 failures",
        ] {
            assert!(denial(yes, "x").is_none(), "{}", yes);
        }
    }

    #[test]
    fn a_no_about_the_item_comes_first() {
        let item = "满减订单按比例退";
        assert_eq!(
            denial("导出还没好，满减没测", item),
            Some(("满减没测".into(), true))
        );
        assert_eq!(
            denial("导出还没好，满减可以", item),
            Some(("导出还没好".into(), false))
        );
        assert_eq!(
            denial(
                "the discount case is untested",
                "Discount orders refund pro rata"
            )
            .map(|(_, about)| about),
            Some(true)
        );
        assert_eq!(
            denial("the export is not tested", "Discount orders are tested")
                .map(|(_, about)| about),
            Some(false)
        );
    }

    #[test]
    fn a_requirement_is_followed_from_question_to_sign_off() {
        let home = crate::testutil::Home::new("requirement-");
        let repo = home.dir.path().join("repo");
        crate::testutil::repository(&repo);
        let project = crate::paths::Project::new(&repo);
        let mut task = crate::tasks::create(
            &repo,
            Some(&repo),
            "Partial refund",
            "",
            "",
            None,
            true,
            &["满减订单按比例退"],
            &[],
            &[],
            None,
        )
        .unwrap();
        let page = card(&task).unwrap();
        assert!(
            page.contains("Nobody has said yet")
                && page.contains("Why this is wanted")
                && page.contains(SCOPE),
            "{}",
            page
        );

        let ask = asks::question(
            &task.id,
            "Do discounts refund pro rata?",
            "Li Si",
            "",
            "",
            None,
            "pro rata",
        )
        .unwrap();
        assert_eq!(assumptions(&task).len(), 1);
        assert!(card(&task)
            .unwrap()
            .contains("Do discounts refund pro rata? → pro rata (Li Si has not answered"));
        assert!(decided(&task).is_none());
        asks::answer_from(&task.id, &ask.id, "Yes, rounded down", "M-1").unwrap();
        assert!(assumptions(&task).is_empty());
        assert!(
            record(&task)[0].starts_with(
                "Decided: Do discounts refund pro rata? → Yes, rounded down (Li Si, M-1"
            ),
            "{:?}",
            record(&task)
        );
        assert_eq!(decided(&task), Some(ask.id));

        let verdict = |task: &Task| {
            let results = crate::tasks::evaluate(&repo, task, false).unwrap();
            results
                .into_iter()
                .find(|item| item.id == "D1")
                .map(|item| (item.status, item.detail))
                .unwrap()
        };
        crate::tasks::dod_attest(&mut task, "D1", "looked at it").unwrap();
        assert_eq!(verdict(&task).0, "pass");
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let change = inbox::add(&project, "Refund cash first", "S1", "prompt")
            .unwrap()
            .unwrap()
            .id;
        assert_eq!(
            verdict(&task).0,
            "pass",
            "nobody said yet that it changes the task"
        );
        inbox::triage(&project, &change, "change", &task.id, "").unwrap();
        let (status, detail) = verdict(&task);
        assert!(
            status == "fail" && detail.contains(&change),
            "{} {}",
            status,
            detail
        );
        assert!(card(&task).unwrap().contains("Changed since"));
        crate::tasks::dod_attest(&mut task, "D1", "looked again").unwrap();
        assert_eq!(verdict(&task).0, "pass");
    }
}
