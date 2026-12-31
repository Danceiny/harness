//! Who a report is for, and what that reader cannot do without.
//!
//! The reader is named by a person or by the task, never guessed. Nobody named: every check is what it was. The
//! checks are about words: that the need is spoken to, not that it is answered well.
use std::collections::BTreeMap;
use std::sync::OnceLock;

use regex::Regex;

use crate::bail;
use crate::config::ReportConfig;
use crate::report;
use crate::tasks::Task;
use crate::util::Result;

/// On a task: no reader, although the engineer's settings name one.
pub const ANY: &str = "any";

/// The section names a reader cannot do without, and the words that show it is there, in English and Chinese.
const NEEDS: [(&str, &str, &str); 10] = [
    (
        "programmer",
        "Proof",
        r"proof|proven|evidence|verified|\btest(?:s|ed)?\b|\bchecks?\b|\bpass(?:es|ed)?\b|证明|验证|证据|测试|检查|通过",
    ),
    (
        "architect",
        "Trade-offs",
        r"trade-?offs?|alternatives?|rejected|instead of|\bcosts?\b|取舍|权衡|备选|代价|放弃|没有选",
    ),
    (
        "quality",
        "Coverage",
        r"coverage|covered|integration|end.to.end|\be2e\b|\btest(?:s|ed)?\b|覆盖|测试|端到端",
    ),
    (
        "quality",
        "Failure and rollback",
        r"roll(?:ed|s)?[ -]?back|\bundo(?:ne)?\b|\brevert|\bfail(?:s|ed|ure)?\b|回滚|回退|撤回|失败|故障",
    ),
    (
        "lead",
        "Ask",
        r"\bask\b|\bdeci(?:de|sions?)\b|\bapprov(?:e|al)\b|your call|\bneed(?:s|ed)?\b[^.\n]{0,20}\byou\b|(?:nothing|no action)[^.\n]{0,12}\bneeded\b|决定|决策|批准|拍板|需要你|请你|无需|不需要",
    ),
    (
        "product-logic",
        "Open decisions",
        r"open (?:decisions?|questions?)|\bdefaults?\b|\bassum|\bdeci(?:de|sions?)\b|待定|待决|默认|假设|决定",
    ),
    (
        "product-design",
        "Deviations",
        r"deviat|\bdiffer|match(?:es)? the design|as designed|偏差|偏离|差异|不一致|不同|与设计",
    ),
    (
        "visual",
        "Differences",
        r"\bdiffer|\bgaps?\b|match(?:es)? the (?:design|reference)|差异|差别|不一致|不同|与设计",
    ),
    (
        "business",
        "Impact",
        r"\bimpact|\baffect|\bcustomers?\b|\busers?\b|\brevenue\b|\borders?\b|影响|客户|用户|收入|订单",
    ),
    (
        "business",
        "Next",
        r"\bnext\b|\bneed(?:s|ed)?\b[^.\n]{0,20}\byou\b|接下来|下一步|后续|需要",
    ),
];

/// The reader a name stands for on a task: one of the audiences, or [`ANY`].
pub fn named(raw: &str) -> Result<String> {
    match raw.trim().to_lowercase().as_str() {
        "" | "none" => Ok(String::new()),
        ANY => Ok(ANY.to_string()),
        name => report::audience(name).map(str::to_string),
    }
}

/// A message that names its own reader, on a first line `For: quality` or `读者：quality`: the reader and the rest.
/// Any other first line is only a line.
pub fn addressed(text: &str) -> Option<(&'static str, &str)> {
    static LINE: OnceLock<Regex> = OnceLock::new();
    let line = LINE.get_or_init(|| Regex::new(r"(?i)\A\s*[*_]*(?:for|reader|读者)[*_]*\s*[:：]\s*[*_`]*([a-z-]+)[*_`]*[ \t]*(?:\r?\n|\z)").expect("reader line"));
    let found = line.captures(text)?;
    Some((report::audience(&found[1]).ok()?, &text[found[0].len()..]))
}

/// Whose measure a message is judged by, and who said so: the task's reader, else the engineer's. A name in the
/// settings that no audience has counts as none here; `harness doctor` says so.
pub fn of(task: Option<&Task>, cfg: &ReportConfig) -> Option<(&'static str, &'static str)> {
    let own = task.map(|task| task.reader.as_str()).unwrap_or_default();
    if own == ANY {
        return None;
    }
    let (name, from) = if own.is_empty() {
        (cfg.audience.as_str(), "[report] audience")
    } else {
        (own, "the task")
    };
    if name.trim().is_empty() {
        return None;
    }
    report::audience(name).ok().map(|known| (known, from))
}

/// From this width on a message to `reader` is judged as a report: half of what they have time for.
pub fn judged_from(reader: &str, cfg: &ReportConfig) -> i64 {
    let usual = if cfg.lint_over_chars != 0 {
        cfg.lint_over_chars
    } else {
        800
    };
    usual.min(report::budget_of(reader) / 2)
}

/// The line that says whose measure was used.
pub fn whose(reader: &str, from: &str) -> String {
    format!(
        "Judged for the reader `{reader}` ({}; named by {from}). Somebody else reads this one? `harness task edit --for <audience>`.",
        report::who_is(reader)
    )
}

pub fn needs_of(reader: &str) -> Vec<&'static str> {
    NEEDS
        .iter()
        .filter(|(who, _, _)| *who == reader)
        .map(|(_, name, _)| *name)
        .collect()
}

/// One line for the brief when a reader is named.
pub fn brief_line(task: Option<&Task>, cfg: &ReportConfig) -> Option<String> {
    let (reader, _) = of(task, cfg)?;
    Some(format!(
        "Your reports are for: {reader} — at most {} characters, not complete without: {}.",
        report::budget_of(reader),
        needs_of(reader).join(", ")
    ))
}

/// Problems with a report for `reader`: the shape within their budget, and what they need that is not there.
pub fn lint(text: &str, cfg: &ReportConfig, reader: &str) -> Result<Vec<String>> {
    Ok(findings(text, cfg, reader)
        .into_iter()
        .map(report::Finding::message)
        .collect())
}

pub(crate) fn findings(text: &str, cfg: &ReportConfig, reader: &str) -> Vec<report::Finding> {
    let mut problems = report::findings(text, cfg, Some(report::budget_of(reader)));
    if !text.trim().is_empty() {
        problems.extend(missing(text, reader).into_iter().map(|(name, asks)| {
            report::Finding::MissingSection(format!(
                "nothing for what the {reader} needs under \"{name}\" — {}. If there is nothing, say so in a line",
                asks.trim_end_matches('.')
            ))
        }));
    }
    problems
}

fn words() -> &'static Vec<Regex> {
    static WORDS: OnceLock<Vec<Regex>> = OnceLock::new();
    WORDS.get_or_init(|| {
        NEEDS
            .iter()
            .map(|(_, _, words)| Regex::new(&format!("(?i){words}")).expect("needs"))
            .collect()
    })
}

/// The needs of `reader` that the text does not speak to, with what each asks for.
fn missing(text: &str, reader: &str) -> Vec<(&'static str, &'static str)> {
    let prose = report::strip_fences(text);
    let lines: Vec<&str> = prose
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    NEEDS
        .iter()
        .zip(words())
        .filter(|((who, _, _), _)| *who == reader)
        .filter(|(_, words)| {
            !(0..lines.len()).any(|at| words.is_match(lines[at]) && says_something(&lines, at))
        })
        .map(|((_, name, _), _)| (*name, report::section_of(reader, name).unwrap_or_default()))
        .collect()
}

/// A heading or a label alone is a promise: something has to follow it before the next one.
fn says_something(lines: &[&str], at: usize) -> bool {
    static LABEL: OnceLock<Regex> = OnceLock::new();
    let label = LABEL.get_or_init(|| {
        Regex::new(
            r"^(?:#+\s.*|[-*+]?\s*(?:\*\*|__)[^*_]+(?:\*\*|__)\s*[:：—-]*|[^:：.。]{1,40}[:：])$",
        )
        .expect("labels")
    });
    if !label.is_match(lines[at]) {
        return true;
    }
    lines.get(at + 1).is_some_and(|next| !label.is_match(next))
}

/// Where versions of one report disagree, or leave out something that is still open. Each version is a name and
/// its text; `open` are the ids and texts of what is not done. It compares numbers and ids, not meaning.
pub fn compare(versions: &[(String, String)], open: &[(String, String)]) -> Vec<String> {
    static COUNT: OnceLock<Regex> = OnceLock::new();
    let count = COUNT.get_or_init(|| {
        Regex::new(r"(?:^|[\s(（,，、。:：*≤≥<>~])(\d[\d,]*(?:\.\d+)?)\s*(?:个|条|项|次|处|份)?\s*(%|[A-Za-z]{2,}|\p{Han}{2})").expect("counts")
    });
    let mut problems = Vec::new();
    let mut counted: BTreeMap<String, Vec<(usize, Vec<String>)>> = BTreeMap::new();
    for (at, (name, text)) in versions.iter().enumerate() {
        let prose = report::strip_fences(text);
        for found in count.captures_iter(&prose) {
            let what = found[2].to_lowercase();
            if [
                "minute", "minutes", "hour", "hours", "second", "seconds", "day", "days", "week",
                "weeks", "ms", "分钟", "小时", "of", "and", "or", "to", "in", "out", "the", "at",
                "on", "by", "am", "pm", "is", "are", "was", "were",
            ]
            .contains(&what.as_str())
            {
                continue;
            }
            let what = what
                .strip_suffix('s')
                .filter(|short| short.len() > 2)
                .unwrap_or(&what)
                .to_string();
            let number = found[1].replace(',', "").trim_end_matches('.').to_string();
            let seen = counted.entry(what).or_default();
            match seen.last_mut().filter(|(version, _)| *version == at) {
                Some((_, numbers)) => numbers.push(number),
                None => seen.push((at, vec![number])),
            }
        }
        for (id, text) in open {
            let word =
                Regex::new(&format!(r"(?-u:\b){}(?-u:\b)", regex::escape(id))).expect("an id");
            if !word.is_match(&prose) && !prose.contains(text.as_str()) {
                problems.push(format!(
                    "{name} does not say that {id} is open: {}",
                    crate::util::one_line(text, 80)
                ));
            }
        }
    }
    for (what, seen) in counted {
        let agree = seen.iter().all(|(_, one)| {
            seen.iter()
                .all(|(_, other)| one.iter().any(|number| other.contains(number)))
        });
        if !agree {
            let said: Vec<String> = seen
                .iter()
                .map(|(at, numbers)| format!("{} ({})", numbers.join(", "), versions[*at].0))
                .collect();
            problems.push(format!("the versions differ on \"{what}\": {}. Give the same number, or name what each one counts", said.join("; ")));
        }
    }
    problems
}

/// The run ids a text cites, each once.
pub fn runs(text: &str) -> std::collections::BTreeSet<String> {
    static RUN: OnceLock<Regex> = OnceLock::new();
    let run =
        RUN.get_or_init(|| Regex::new(r"(?-u:\b)E-\d{8}-[0-9a-f]+(?-u:\b)").expect("run ids"));
    run.find_iter(text)
        .map(|found| found.as_str().to_string())
        .collect()
}

/// The readers in `--for lead,quality`.
pub fn list(raw: &str) -> Result<Vec<&'static str>> {
    let mut readers = Vec::new();
    for name in raw
        .split([',', '，'])
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        let known = report::audience(name)?;
        if readers.contains(&known) {
            bail!("`{known}` is named twice in --for");
        }
        readers.push(known);
    }
    Ok(readers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_need_is_a_section_and_every_reader_has_one() {
        for (who, name, _) in NEEDS {
            assert!(report::section_of(who, name).is_some(), "{who} {name}");
        }
        for (who, _) in report::AUDIENCES {
            assert!(!needs_of(who).is_empty(), "{who}");
        }
    }

    #[test]
    fn a_need_is_met_by_words_and_not_by_an_empty_heading() {
        let lacks = |reader: &str, text: &str| {
            missing(text, reader)
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>()
        };
        for (reader, text) in [
            ("lead", "Refunds work.\n\n**Ask:** none."),
            ("lead", "退款已经可用。\n\n需要你决定：是否周五上线。"),
            ("lead", "退款已经可用，无需你处理。"),
            ("lead", "Refunds work.\n\n## Ask\n\nShip on Friday?"),
            ("quality", "Safe to ship.\n\n- Integration tests cover the refund.\n- Undo: redeploy the last build."),
            ("quality", "可以上线。\n\n集成测试覆盖了退款；出问题就回滚到上一版。"),
            ("programmer", "Refunds work.\n\nThe new test passes."),
        ] {
            assert!(lacks(reader, text).is_empty(), "{reader}: {text}");
        }
        assert_eq!(
            lacks(
                "lead",
                "Refunds work.\n\nThe rounding was wrong in two places."
            ),
            ["Ask"]
        );
        assert_eq!(
            lacks("lead", "Refunds work.\n\n## Ask\n\n## Risk\n\nRounding."),
            ["Ask"]
        );
        assert_eq!(
            lacks("lead", "Refunds work.\n\n**Ask**\n\n**Risk**\n\nRounding."),
            ["Ask"]
        );
        assert_eq!(lacks("lead", "Refunds work.\n\n```\ndecide\n```"), ["Ask"]);
        assert_eq!(
            lacks("quality", "Safe to ship.\n\nNothing else changed."),
            ["Coverage", "Failure and rollback"]
        );
    }

    #[test]
    fn a_first_line_may_name_the_reader() {
        assert_eq!(addressed("For: qa\n\nSafe."), Some(("quality", "\nSafe.")));
        assert_eq!(
            addressed("**读者**：`lead`\n完成。"),
            Some(("lead", "完成。"))
        );
        for text in [
            "For: customers\nx",
            "For: lead times see below\nx",
            "Done.\nFor: lead\nx",
            "",
        ] {
            assert_eq!(addressed(text), None, "{text}");
        }
    }

    #[test]
    fn versions_agree_on_numbers_and_name_what_is_open() {
        let version = |name: &str, text: &str| (name.to_string(), text.to_string());
        let open = [("D2".to_string(), "The refund is idempotent".to_string())];
        let same = [
            version("lead.md", "Not done: D2 is open. 12 tests pass."),
            version(
                "quality.md",
                "12 tests cover the refund; D2 is open. 3 of them are new.",
            ),
            version("dev.md", "未完成：D2。12 tests, 1,200 lines."),
        ];
        assert!(
            compare(&same, &open).is_empty(),
            "{:?}",
            compare(&same, &open)
        );
        let apart = [
            version("lead.md", "Refunds work. 12 tests pass."),
            version("quality.md", "D2 is open. 13 tests pass."),
        ];
        let found = compare(&apart, &open);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("lead.md does not say that D2 is open"));
        assert!(
            found[1].contains("12 (lead.md); 13 (quality.md)"),
            "{found:?}"
        );
        let chinese = [
            version("a", "跑了 12 个测试。"),
            version("b", "跑了 13 个测试。"),
        ];
        assert_eq!(compare(&chinese, &[]).len(), 1);
    }
}
