//! Reports: conclusion first, for the person who reads it.
//!
//! Two tools. [`skeleton`] gives the shape of a report for one of eight audiences, pre-filled with the
//! facts on record for the task, so the writer starts from evidence instead of from memory. [`lint`]
//! checks the pyramid mechanically: a short lead that is a conclusion, paragraphs short enough to be
//! layers, a few marked key points, a length budget.

use std::sync::OnceLock;

use regex::Regex;

use crate::bail;
use crate::config::{self, ReportConfig};
use crate::util::{self, Result};

/// One audience of a report: who reads it, what they need, the total budget in display units, sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Audience {
    pub who: &'static str,
    pub need: &'static str,
    pub budget: i64,
    pub sections: &'static [&'static str],
}

/// The audiences of a report, by name, with the Python's exact text and budgets.
pub static AUDIENCES: &[(&str, Audience)] = &[
    (
        "programmer",
        Audience {
            who: "the engineer who reviews or continues the code",
            need: "the micro view: exactly what changed, where, and how it was proven",
            budget: 2400,
            sections: &[
                "**Conclusion** — what now works (or does not), in one sentence.",
                "**Changes** — file by file: what and why; anything surprising in the diff.",
                "**Proof** — the checks run and their evidence ids; what was *not* tested. For material measurements, put the filled `harness report --pr` section in the PR and link it from the handoff and release notes.",
                "**Watch out** — edge cases, follow-ups, things the next person must know.",
            ],
        },
    ),
    (
        "architect",
        Audience {
            who: "the person who owns the system's shape",
            need: "the macro view: boundaries, dependencies, trade-offs",
            budget: 2400,
            sections: &[
                "**Conclusion** — the decision taken and its one-line justification.",
                "**Shape** — which modules, services or contracts are touched; what depends on what now.",
                "**Trade-offs** — the alternatives rejected and what this choice costs.",
                "**Debt** — what was added or paid down; what should change next and when.",
            ],
        },
    ),
    (
        "quality",
        Audience {
            who: "whoever answers for stability and compatibility",
            need: "risk: what can break, for whom, and how it is contained",
            budget: 2000,
            sections: &[
                "**Conclusion** — safe to ship or not, and the condition if conditional.",
                "**Compatibility** — backward and forward: data, APIs, clients, configuration, rollout order.",
                "**Coverage** — unit, integration, API, end to end: what each proved, with evidence ids. Link the PR's Before / After measurements and limits.",
                "**Failure and rollback** — how it fails, how it is noticed, how it is undone.",
            ],
        },
    ),
    (
        "lead",
        Audience {
            who: "a manager with one minute",
            need: "the result and the decision or support you need from them",
            budget: 600,
            sections: &[
                "**Conclusion** — done, not done or blocked: the outcome in one sentence.",
                "**Ask** — the decision or support needed, with your recommended default; `none` if none.",
                "**Risk** — the one that matters, and what you did about it.",
            ],
        },
    ),
    (
        "product-logic",
        Audience {
            who: "the product manager who owns the rules",
            need: "the business logic: what the system now does in which situation",
            budget: 1800,
            sections: &[
                "**Conclusion** — what users can now do, or what rule changed.",
                "**Rules** — the behaviour as rules or a small table: situation → outcome, including the edge cases.",
                "**Open decisions** — product questions you answered by default; say the default.",
            ],
        },
    ),
    (
        "product-design",
        Audience {
            who: "the designer who owns the flow",
            need: "the product design: the path a user walks and where it changes",
            budget: 1800,
            sections: &[
                "**Conclusion** — which flow changed and the effect on the user.",
                "**Flow** — step by step from the user's side: entry, states, errors, empty and loading cases.",
                "**Deviations** — where the build differs from the design, and why.",
            ],
        },
    ),
    (
        "visual",
        Audience {
            who: "whoever judges how it looks",
            need: "the visual result: what is on screen, compared with the intent",
            budget: 1200,
            sections: &[
                "**Conclusion** — matches the design or not; the gaps in one sentence.",
                "**Screens** — screenshots or recordings (workspace-relative paths), per state and breakpoint.",
                "**Differences** — spacing, type, colour, motion that differ from the reference.",
            ],
        },
    ),
    (
        "business",
        Audience {
            who: "the business owner",
            need: "the outcome: who is affected, how much, from when",
            budget: 900,
            sections: &[
                "**Conclusion** — the business result, in the business's words and numbers.",
                "**Impact** — who (customers, operations, revenue), how much, for how long.",
                "**Next** — what happens next and what you need from them, if anything.",
            ],
        },
    ),
];

/// Words for an audience the people using harness already have a name for.
pub static ALIASES: &[(&str, &str)] = &[
    ("dev", "programmer"),
    ("engineer", "programmer"),
    ("coder", "programmer"),
    ("arch", "architect"),
    ("qa", "quality"),
    ("sre", "quality"),
    ("stability", "quality"),
    ("manager", "lead"),
    ("leader", "lead"),
    ("boss", "lead"),
    ("tl", "lead"),
    ("pm", "product-logic"),
    ("product", "product-logic"),
    ("logic", "product-logic"),
    ("design", "product-design"),
    ("ux", "product-design"),
    ("ui", "visual"),
    ("visuals", "visual"),
    ("biz", "business"),
    ("owner", "business"),
];

fn find_audience(key: &str) -> Option<&'static Audience> {
    AUDIENCES
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, audience)| audience)
}

/// The total budget of a known audience, in display units.
pub fn budget_of(key: &str) -> i64 {
    find_audience(key).map_or(0, |audience| audience.budget)
}

/// Who a known audience is.
pub fn who_is(key: &str) -> &'static str {
    find_audience(key).map_or("", |audience| audience.who)
}

/// What a named section of a known audience's report is to say.
pub fn section_of(key: &str, name: &str) -> Option<&'static str> {
    let label = format!("**{name}** — ");
    find_audience(key)?
        .sections
        .iter()
        .find_map(|section| section.strip_prefix(label.as_str()))
}

/// The audience a name or alias stands for. Python spells the error's name with `%r`, single quotes.
pub fn audience(name: &str) -> Result<&'static str> {
    let key = name.trim().to_lowercase();
    let resolved = ALIASES
        .iter()
        .find(|(alias, _)| *alias == key.as_str())
        .map(|(_, target)| *target)
        .or_else(|| {
            AUDIENCES
                .iter()
                .find(|(name, _)| *name == key.as_str())
                .map(|(name, _)| *name)
        });
    match resolved {
        Some(key) => Ok(key),
        None => bail!(
            "unknown audience {} (one of: {})",
            quoted(name),
            AUDIENCES
                .iter()
                .map(|(name, _)| *name)
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// The way Python's `%r` quotes a plain name: single quotes, unless it holds one and no double quote.
fn quoted(text: &str) -> String {
    if text.contains('\'') && !text.contains('"') {
        format!("\"{}\"", text)
    } else {
        format!("'{}'", text)
    }
}

/// The task a report is about, as the facts on record state it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskFacts {
    pub id: String,
    pub title: String,
    /// `active`, `done`, `stalled`, … as the task record spells it.
    pub state: String,
    /// Empty when the task names no goal.
    pub goal: String,
    /// The conclusion the task already carries; empty when there is none.
    pub summary: String,
}

/// One Definition-of-Done verdict of the task.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DoDFacts {
    pub id: String,
    /// `pass`, `fail`, `waived`, … printed uppercased.
    pub status: String,
    pub text: String,
    /// The evidence id that proves it, when there is one.
    pub evidence: String,
    /// Why it failed; printed only for a result that is not a pass.
    pub detail: String,
}

/// One recent verification run of the task.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EvidenceFacts {
    pub id: String,
    /// `None` renders the way the Python would have printed it (`None`); recorded runs always carry one.
    pub exit_code: Option<i64>,
    /// Empty renders as `run`, the Python's fallback.
    pub label: String,
    pub command: String,
}

/// The facts on record for one task, as [`skeleton`] prints them under "Facts on record".
///
/// The caller (the tasks and evidence modules, ported in a later wave) fills this from the task
/// record, its Definition-of-Done results, the recent evidence the task ran and the change's
/// shortstat. The section is printed only when `task` is set — the Python prints it only for a task —
/// and the evidence given here must already be filtered to the task, as the Python filtered by
/// `task_id` while reading.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    pub task: Option<TaskFacts>,
    pub results: Vec<DoDFacts>,
    pub evidence: Vec<EvidenceFacts>,
    /// `git diff --shortstat <base>...HEAD` of the task's change; trimmed at render, `None` when there is none.
    pub change: Option<String>,
    /// What was decided, assumed and changed on the way, a line each.
    pub record: Vec<String>,
}

/// Keep applicable tables in order. Only measurements need the notes.
pub const PR_MEASUREMENTS: &str = "## Before / After

| Scenario | Before | After |
| --- | --- | --- |
| <user action> | <previous behavior> | <current behavior> |

| Metric | Before | After |
| --- | ---: | ---: |
| <what was measured> | <value with unit, or unavailable with a reason> | <value with unit> |

- Reproduce: <command or procedure, workload, environment and repetitions>
- Evidence: <revisions and results or durable source>
- Limits: <scope, variability and what was not tested>";

const SCENARIO_COLUMNS: [&str; 3] = ["Scenario", "Before", "After"];
const INLINE_COLUMNS: [&str; 3] = ["Metric", "Before", "After"];
const TABLE_COLUMNS: [&str; 4] = ["Metric", "Unit", "Before", "After"];
const SECTION_NOTES: [&str; 3] = ["Reproduce", "Evidence", "Limits"];

/// A structural check only. Comparability and the figures themselves need a reviewer.
pub fn lint_measurements(text: &str) -> Vec<String> {
    static COMMENTS: OnceLock<Regex> = OnceLock::new();
    let prose = strip_fences(text);
    let prose = COMMENTS
        .get_or_init(|| Regex::new(r"(?s)<!--.*?(?:-->|\z)").expect("HTML comments"))
        .replace_all(&prose, "");
    let lines: Vec<_> = prose.lines().map(str::trim).collect();
    let headings: Vec<_> = lines
        .iter()
        .enumerate()
        .filter_map(|(at, &line)| (line == "## Before / After").then_some(at))
        .collect();
    if headings.is_empty() {
        return vec!["missing ## Before / After (print it with `harness report --pr`)".into()];
    }
    let mut problems = Vec::new();
    for (number, &heading) in headings.iter().enumerate() {
        let start = heading + 1;
        let end = start
            + lines[start..]
                .iter()
                .take_while(|line| !line.starts_with("## ") && !line.starts_with("# "))
                .count();
        // Keep the old scope: a lone section can make a claim in the summary, whereas with
        // several sections each comparison belongs to its own section.
        let outside = if headings.len() == 1 {
            [&lines[..heading], &lines[end..]]
        } else {
            [&[][..]; 2]
        };
        for issue in measurement_problems(&lines[start..end], outside) {
            problems.push(format!("Before / After {}: {issue}", number + 1));
        }
    }
    problems
}

fn measurement_problems(section: &[&str], outside: [&[&str]; 2]) -> Vec<String> {
    let fields: Vec<_> = section
        .iter()
        .filter_map(|line| line.strip_prefix("- ")?.split_once(':'))
        .collect();
    let mut problems = Vec::new();
    // A legacy list may also carry a table of supporting data. Don't mistake that for its format.
    let legacy = TABLE_COLUMNS
        .iter()
        .all(|column| fields.iter().any(|(name, _)| name == column));
    let table = section.iter().position(|line| starts_table(line));
    if let Some(start) = table.filter(|_| !legacy) {
        let mut start = start;
        let mut end = table_end(section, start);
        let header = table_cells(section[start]);
        if matches!(header.first(), Some(&"Scenario") | Some(&"场景")) {
            let columns = [header[0], SCENARIO_COLUMNS[1], SCENARIO_COLUMNS[2]];
            table_problems(&section[start..end], &columns, false, &mut problems);
            let Some(next) = section[end..].iter().position(|line| starts_table(line)) else {
                if fields
                    .iter()
                    .any(|(name, _)| TABLE_COLUMNS.contains(name) || SECTION_NOTES.contains(name))
                {
                    problems.push("keep measurement fields with a metric table".into());
                }
                return problems;
            };
            start = end + next;
            end = table_end(section, start);
        }
        if section[end..].iter().any(|line| starts_table(line)) {
            problems.push("use at most one scenario table followed by one metric table".into());
        }
        for name in TABLE_COLUMNS {
            if fields.iter().any(|(field, _)| *field == name) {
                problems.push(format!(
                    "the table already gives `{name}`: keep the comparison in the table or in a list, not in both"
                ));
            }
        }
        // A gain can belong to a particular row with a baseline. Outside the table there is
        // no row to attach it to, so a shared gain claim requires a baseline in every row.
        let shared_gain = [outside[0], &section[..start], &section[end..], outside[1]]
            .iter()
            .any(|lines| gain().is_match(&lines.join("\n")));
        let columns: &[&str] = if table_cells(section[start]) == INLINE_COLUMNS {
            &INLINE_COLUMNS
        } else {
            &TABLE_COLUMNS
        };
        table_problems(&section[start..end], columns, shared_gain, &mut problems);
    } else {
        let claim = [outside[0], section, outside[1]].concat().join("\n");
        list_problems(
            &fields,
            &TABLE_COLUMNS,
            gain().is_match(&claim),
            &mut problems,
        );
    }
    list_problems(&fields, &SECTION_NOTES, false, &mut problems);
    problems
}

fn list_problems(
    fields: &[(&str, &str)],
    names: &[&str],
    claims_gain: bool,
    problems: &mut Vec<String>,
) {
    for &field in names {
        let mut values = fields
            .iter()
            .filter_map(|&(name, value)| (name == field).then_some(value));
        match (values.next(), values.next()) {
            (Some(value), None) => problems.extend(value_problem(field, value, claims_gain)),
            _ => problems.push(format!("expected one `{field}` line")),
        }
    }
}

fn starts_table(line: &str) -> bool {
    !line.starts_with("- ")
        && (line.starts_with('|')
            || (line.contains('|')
                && table_cells(line)
                    .iter()
                    .any(|cell| TABLE_COLUMNS.contains(cell))))
}

fn table_end(section: &[&str], start: usize) -> usize {
    start
        + section[start..]
            .iter()
            .take_while(|line| !line.is_empty() && line.contains('|') && !line.starts_with("- "))
            .count()
}

fn table_problems(lines: &[&str], columns: &[&str], shared_gain: bool, problems: &mut Vec<String>) {
    let header = table_cells(lines[0]);
    if header.len() != columns.len() {
        problems.push(format!(
            "the Before / After table needs {} columns ({}), found {}",
            columns.len(),
            columns.join(", "),
            header.len()
        ));
        return;
    }
    if header != columns {
        problems.push(format!(
            "the Before / After table needs the columns {}, found {}",
            columns.join(", "),
            header.join(", ")
        ));
        return;
    }
    let separator = lines.get(1).map_or_else(Vec::new, |line| table_cells(line));
    if separator.len() != columns.len() || !separator.iter().all(|cell| is_alignment(cell)) {
        problems.push(
            "the Before / After table needs a separator row with one delimiter per column".into(),
        );
        return;
    }
    if lines.len() == 2 {
        problems.push("the Before / After table needs at least one data row".into());
    }
    for (at, line) in lines[2..].iter().enumerate() {
        let row = at + 1;
        let cells = table_cells(line);
        if cells.len() != columns.len() {
            problems.push(format!(
                "row {row} of the Before / After table has {} cells, expected {}",
                cells.len(),
                columns.len()
            ));
            continue;
        }
        let claims_gain = shared_gain || gain().is_match(line);
        for (column, cell) in columns.iter().copied().zip(cells) {
            let problem = if columns[0] == "Metric" {
                value_problem(column, cell, claims_gain)
            } else {
                missing_value(column, cell)
            };
            if let Some(problem) = problem {
                problems.push(format!("row {row}: {problem}"));
            }
        }
    }
}

/// A cell may contain a pipe escaped with a backslash, including inside inline code.
fn table_cells(line: &str) -> Vec<&str> {
    let line = line.strip_prefix('|').unwrap_or(line);
    let mut cells = Vec::new();
    let mut start = 0;
    let mut escape = false;
    for (at, byte) in line.bytes().enumerate() {
        if byte == b'|' && !escape {
            cells.push(line[start..at].trim());
            start = at + 1;
        }
        escape = byte == b'\\' && !escape;
    }
    if start < line.len() {
        cells.push(line[start..].trim());
    }
    cells
}

fn is_alignment(cell: &str) -> bool {
    let dashes = cell.strip_prefix(':').unwrap_or(cell);
    let dashes = dashes.strip_suffix(':').unwrap_or(dashes);
    !dashes.is_empty() && dashes.bytes().all(|byte| byte == b'-')
}

fn missing_value(field: &str, value: &str) -> Option<String> {
    let value = value.trim().trim_matches('`').trim();
    if value.is_empty() || value.starts_with('<') || matches!(value, "-" | "..." | "N/A" | "TBD") {
        return Some(format!("fill in `{field}`"));
    }
    None
}

fn value_problem(field: &str, value: &str, claims_gain: bool) -> Option<String> {
    if let Some(problem) = missing_value(field, value) {
        return Some(problem);
    }
    let value = value.trim().trim_matches('`').trim();
    if field == "Before" && value.starts_with("unavailable") {
        let reason = value
            .trim_start_matches("unavailable")
            .trim_matches([' ', '-', '—', ':']);
        if reason.is_empty() || reason.contains(['%', '％']) || claims_gain {
            return Some("say why Before is unavailable and make no gain claim".into());
        }
    } else if matches!(field, "Before" | "After") && !value.chars().any(|c| c.is_numeric()) {
        return Some(format!("give the measured number for `{field}`"));
    } else if field == "Evidence" && local().is_match(value) {
        return Some(
            "include the result and source in the PR alongside any local references".into(),
        );
    }
    None
}

/// A quantified comparison: a word that claims a direction, and a number with a unit of ratio.
fn gain() -> &'static Regex {
    static GAIN: OnceLock<Regex> = OnceLock::new();
    GAIN.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)(?:faster|slower|cheaper|reduced?|improved?|saved?|gain|lower|down|up by|提升|减少|下降|缩短|加速|提速|降低|提高|快了)[^\n]{0,32}\d\s*(?:%|％|x\b|×|倍)",
            r"|\d\s*(?:%|％|x|×|倍)\s*(?:faster|slower|cheaper|reduction|gain|improvement|less|lower|提升|减少|加速)"
        )).expect("quantified comparison")
    })
}

/// Evidence that only the machine that made it can open.
fn local() -> &'static Regex {
    static LOCAL: OnceLock<Regex> = OnceLock::new();
    LOCAL.get_or_init(|| {
        Regex::new(r"(?i)^(?:[\s`,、;/]+|E-[a-z0-9-]+|(?:see )?chat(?: only)?|聊天(?:记录)?|(?:/tmp/|/private/tmp/|/var/folders/|file:|~/)\S+)+$")
            .expect("nonportable evidence")
    })
}

/// The shape of a report for one audience, pre-filled with the facts on record.
pub fn skeleton(name: &str, facts: Option<&Facts>) -> Result<String> {
    skeletons(&[audience(name)?], facts)
}

/// The same for several audiences: a shape for each, and one set of facts for all of them.
pub fn skeletons(names: &[&'static str], facts: Option<&Facts>) -> Result<String> {
    let cfg = config::load_engineer()?.report;
    let mut lines = Vec::new();
    for key in names {
        let audience = find_audience(key).expect("audience() only returns known names");
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.extend([
            format!("# Report for: {} — {}", key, audience.who),
            format!("They need {}.", audience.need),
            format!(
                "Budget: {} characters in all; the first paragraph is the conclusion, at most {}. Each paragraph \
                 below it is one layer, at most {}. Mark the key points in **bold** (at most {}). No preamble, no \
                 narration of what you did.",
                audience.budget,
                cfg.lead_max_chars,
                cfg.lead_max_chars * 3,
                cfg.max_highlights
            ),
            String::new(),
            "## Shape".to_string(),
        ]);
        lines.extend(
            audience
                .sections
                .iter()
                .map(|section| format!("- {}", section)),
        );
        lines.push(format!(
            "Not complete without: {}. If there is nothing, say so.",
            crate::readers::needs_of(key).join(", ")
        ));
    }
    if let Some(task) = facts.and_then(|facts| facts.task.as_ref()) {
        lines.push(String::new());
        lines.push("## Facts on record (use these; do not restate from memory)".to_string());
        lines.push(format!(
            "- Task: {} ({}) [{}]",
            task.title, task.id, task.state
        ));
        if !task.goal.is_empty() {
            lines.push(format!("- Goal: {}", task.goal));
        }
        if !task.summary.is_empty() {
            lines.push(format!("- Conclusion on record: {}", task.summary));
        }
        if let Some(facts) = facts {
            lines.extend(facts.record.iter().map(|line| format!("- {}", line)));
            for result in &facts.results {
                let detail = if !result.detail.is_empty()
                    && (result.status != "pass" || result.detail.starts_with("attested"))
                {
                    format!(" — {}", util::one_line(&result.detail, 100))
                } else {
                    String::new()
                };
                let proof = if result.evidence.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", result.evidence)
                };
                lines.push(format!(
                    "- DoD {}: {} — {}{}{}",
                    result.id,
                    result.status.to_uppercase(),
                    result.text,
                    proof,
                    detail
                ));
            }
            for entry in &facts.evidence {
                let code = match entry.exit_code {
                    Some(code) => code.to_string(),
                    None => "None".to_string(),
                };
                let label = if entry.label.is_empty() {
                    "run"
                } else {
                    entry.label.as_str()
                };
                lines.push(format!(
                    "- Evidence: {} — `{}` ({}) exit {}",
                    label,
                    util::one_line(&entry.command, 80),
                    entry.id,
                    code
                ));
            }
            if let Some(change) = facts.change.as_deref() {
                lines.push(format!("- Change: {}", change.trim()));
            }
        }
    }
    lines.push(String::new());
    lines.push(if names.len() == 1 {
        format!("Check the result with `harness report lint <file> --for {}` before you send it.", names[0])
    } else {
        format!(
            "Write one file for each, from the same facts, and name every open item by its id. Then \
             `harness report lint <file> <file> ... --for {}` checks each for its reader and compares their numbers.",
            names.join(",")
        )
    });
    Ok(lines.join("\n"))
}

// --- lint -----------------------------------------------------------------------------------------------

/// Display units: a CJK character counts two, so budgets mean the same in any language.
///
/// Built on the same unicode-width table as [`util::display_width`], but every character counts at
/// least one — the Python's `east_asian_width` test had no zero-width characters, and a newline
/// inside a report is a real one against the budget.
pub fn width(text: &str) -> usize {
    use unicode_width::UnicodeWidthChar;
    text.chars()
        .map(|c| if c.width() == Some(2) { 2 } else { 1 })
        .sum()
}

fn bold() -> &'static Regex {
    static BOLD: OnceLock<Regex> = OnceLock::new();
    BOLD.get_or_init(|| Regex::new(r"\*\*[^*\n]+\*\*|__[^_\n]+__").expect("bold pattern"))
}

/// Fenced code, removed before a report is judged. The Python matches ``(```|~~~).*?(\1|$)``: the
/// fence closes at its own marker or at the end of the text, where `$` also matches just before a
/// trailing newline (kept, not removed).
fn fence() -> &'static fancy_regex::Regex {
    static FENCE: OnceLock<fancy_regex::Regex> = OnceLock::new();
    FENCE.get_or_init(|| {
        fancy_regex::Regex::new(r#"(?s)(```|~~~).*?(\1|(?=\n?\z))"#).expect("fence pattern")
    })
}

pub(crate) fn strip_fences(text: &str) -> String {
    let mut out = String::new();
    let mut last = 0;
    for found in fence().find_iter(text).flatten() {
        out.push_str(&text[last..found.start()]);
        last = found.end();
    }
    out.push_str(&text[last..]);
    out
}

fn paragraph_breaks() -> &'static Regex {
    static BREAKS: OnceLock<Regex> = OnceLock::new();
    BREAKS.get_or_init(|| Regex::new(r"\n\s*\n").expect("paragraph splitter"))
}

fn rule_line() -> &'static Regex {
    static RULE: OnceLock<Regex> = OnceLock::new();
    RULE.get_or_init(|| Regex::new(r"\A\s*[-*_=]{3,}\s*\z").expect("rule pattern"))
}

/// The lines of a block that are prose: headings and rules are structure, not sentences.
fn prose_lines(block: &str) -> Vec<&str> {
    block
        .lines()
        .filter(|line| {
            !line.trim().is_empty()
                && !line.trim_start().starts_with('#')
                && !rule_line().is_match(line)
        })
        .collect()
}

/// Whether a block opens with a list item, a table row or a quotation: a layer made of rows, each
/// short by construction, and left to the total budget.
fn structured() -> &'static Regex {
    static STRUCTURED: OnceLock<Regex> = OnceLock::new();
    STRUCTURED.get_or_init(|| {
        Regex::new(r"^\s*(?:[-*+]\s|\d+[.)]\s|>\s?|\|)").expect("structured pattern")
    })
}

/// Vague hedging phrases in an opening conclusion that blur verified facts and unknowns.
fn hedge() -> &'static Regex {
    static HEDGE: OnceLock<Regex> = OnceLock::new();
    HEDGE.get_or_init(|| {
        Regex::new(
            r"(?i)\b(?:probably|mostly\s+(?:done|works?|working|fixed|passing)|should\s+(?:work|be\s+fine|pass)|seems?\s+(?:to\s+work|fine|good|ok)|looks?\s+(?:fine|good|ok)\s+to\s+me|might\s+work|roughly\s+done)\b|基本(?:完成|没问题|正常|可用|搞定|好了)|大致(?:完成|正常|没问题|可用)|应该(?:没问题|可以|能跑|正常|好了)|好像(?:好了|没问题|正常)|差不多(?:完成|好了|行了)",
        )
        .expect("hedge pattern")
    })
}

/// The first paragraph a reader meets, skipping headings and rules.
pub fn lead_of(text: &str) -> String {
    for block in paragraph_breaks().split(text.trim()) {
        let kept = prose_lines(block);
        if !kept.is_empty() {
            return kept.join("\n").trim().to_string();
        }
    }
    String::new()
}

/// Check each reference independently. Markdown decoration and generic field names
/// do not explain an ID. Never infer a business meaning from the ID itself.
pub(crate) fn identifier_problems(text: &str) -> Vec<String> {
    static IDS: OnceLock<Regex> = OnceLock::new();
    static FIELD: OnceLock<Regex> = OnceLock::new();
    static COMMAND: OnceLock<Regex> = OnceLock::new();
    static LABELED: OnceLock<Regex> = OnceLock::new();
    let labeled = LABELED.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:[a-z]+[ _-]?)?(?:id|uuid|编号|标识符)\s*[:：=]\s*([a-z0-9][a-z0-9_.-]*)$",
        )
        .expect("explicit ID field")
    });
    let ids = IDS.get_or_init(|| {
        Regex::new(concat!(
            r"(?x)(?-u:\b)(?:[TERM]-[a-zA-Z0-9_-]+|",
            r"(?i:[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}|[a-f0-9]{7,64}|",
            r"(?:PR|issue)\s*\#?\d+|HTTP\s+[45]\d\d|(?:status|code)\s*=\s*\d+)|",
            r"[A-Z]{2,12}-\d+|[a-zA-Z]{1,16}[_-][A-Za-z0-9_-]{3,}|[0-9]+|[A-Za-z0-9]{12,})(?-u:\b)|\#\d+"
        ))
        .expect("identifier formats")
    });
    let field = FIELD.get_or_init(|| Regex::new(
        r"(?i)(?:^|\s)(?:api|endpoint|id|uuid|sha|pr|issue|commit|task|evidence|approval|request|order|ticket|error|status)(?:\s*(?:id|number|code))?$|(?:接口|订单|任务|证据|审批|工单|错误|状态|用户|请求|提交|记录)(?:号|编号|码|id)?$"
    ).expect("identifier field"));
    let command = COMMAND.get_or_init(|| {
        Regex::new(r"(?:^|\x60)(?:harness |approve |deny |git (?:show|checkout|revert) )[^\x60]*")
            .expect("literal command")
    });
    let mut columns = Vec::new();
    let mut in_table = false;
    let mut problems = Vec::new();
    for line in strip_fences(text).lines() {
        let row = line.trim().trim_matches('|');
        let header = !in_table;
        in_table = row.contains('|');
        if !in_table {
            columns.clear();
        }
        for (i, raw) in row.split('|').enumerate() {
            let raw = command.replace_all(raw.trim(), " ");
            let cell = raw.replace(['*', '`'], "");
            let cell = cell.trim();
            if header && in_table && field.is_match(cell) {
                columns.push(i);
            }
            if let Some(captures) = labeled.captures(cell) {
                problems.push(identifier_hint(&captures[1]));
                if problems.len() == 4 {
                    return problems;
                }
                continue;
            }
            let mut previous_end = 0;
            for m in ids.find_iter(cell) {
                let id = m.as_str();
                let before = &cell[..m.start()];
                let after = &cell[m.end()..];
                if before.ends_with('/')
                    || before.ends_with('.')
                    || after.starts_with('/')
                    || before
                        .rsplit(char::is_whitespace)
                        .next()
                        .is_some_and(|word| word.contains("://"))
                {
                    continue;
                }
                let prefix =
                    before.trim_end_matches([' ', ':', '：', '#', '=', '(', '（', '[', '【']);
                let numeric = id.bytes().all(|b| b.is_ascii_digit());
                let explicit = field.is_match(prefix)
                    || columns.contains(&i)
                    || after.starts_with("接口")
                    || after.starts_with(" API");
                if numeric
                    && (!explicit
                        || after
                            .trim_start()
                            .starts_with(['.', '%', '元', '个', '次', '天', '条', '年']))
                {
                    continue;
                }
                if id.bytes().all(|b| b.is_ascii_alphanumeric())
                    && id.len() >= 12
                    && !id.bytes().all(|b| b.is_ascii_hexdigit())
                    && id.bytes().filter(u8::is_ascii_digit).count() < 3
                {
                    continue;
                }
                if !numeric
                    && !id.contains(|c: char| c.is_ascii_digit())
                    && !(explicit
                        && (7..=64).contains(&id.len())
                        && id.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    continue;
                }
                // A previous ID cannot serve as the name of the next one.
                let context = prefix
                    .get(previous_end..)
                    .unwrap_or("")
                    .rsplit(['。', '，', '；', ',', ';', '!', '?', '！', '？'])
                    .next()
                    .unwrap_or("")
                    .trim();
                let label = field.replace(context, "");
                let label = label.trim_matches(|c: char| !c.is_alphanumeric());
                previous_end = m.end();
                let generic = matches!(
                    label.to_ascii_lowercase().as_str(),
                    "" | "see"
                        | "use"
                        | "the"
                        | "check"
                        | "run"
                        | "please"
                        | "passed"
                        | "failed"
                        | "done"
                        | "is"
                        | "the task is"
                        | "task id"
                        | "see task"
                        | "本次"
                        | "当前"
                        | "这是"
                        | "已提交"
                        | "已创建"
                        | "等待"
                        | "已通过测试"
                        | "测试通过"
                        | "任务编号为"
                        | "审批编号为"
                        | "证据编号为"
                        | "请看"
                        | "见"
                        | "参见"
                        | "查看"
                        | "调用"
                        | "使用"
                        | "请求"
                        | "供应商"
                        | "编号"
                        | "已完成"
                        | "结果"
                        | "通过"
                        | "请批准"
                        | "call"
                );
                // A path and the ID may share one parenthesis after a name.
                let grouped = before.rsplit_once(['(', '（']).is_some_and(|(name, rest)| {
                    !rest.contains([')', '）']) && rest.contains('/') && !name.trim().is_empty()
                });
                if generic && !grouped {
                    problems.push(identifier_hint(id));
                    if problems.len() == 4 {
                        return problems;
                    }
                }
            }
        }
    }
    problems
}

fn identifier_hint(id: &str) -> String {
    format!("Explain what {} refers to first, then put it in parentheses. If unknown, say so. Never guess.", util::truncate(id, 80))
}

#[test]
fn readable_identifiers() {
    for bad in [
        "ID: 123",
        "ID: u_6ZH4Yd",
        "task 123",
        "UUID: external_key",
        "任务T-demo-20261223-fix未完成",
        "证据：E-20261223-abc123",
        "R-20261223-abc123 等待审批",
        "aB9012cX345678",
        "订单号 7004218",
    ] {
        assert!(!identifier_problems(bad).is_empty(), "{bad}");
    }
    for id in [
        "T-harness-20261223-de12ab34",
        "E-20261223-f0b123",
        "R-20261223-a1b2c3",
        "PR #168",
        "#168",
        "72448a6",
        "HTTP 429",
        "status=3",
        "ABC-123",
        "ord_a8912bf",
        "550e8400-e29b-41d4-a716-446655440000",
    ] {
        assert!(
            !identifier_problems(&format!("**`{id}`**")).is_empty(),
            "{id}"
        );
        assert!(
            identifier_problems(&format!("订单取消（`{id}`）")).is_empty(),
            "{id}"
        );
    }
    for good in [
        "`approve R-20261223-a1b2c3`",
        "https://example.org/72448a6",
        "2026-12-23",
        "10,000 元",
        "release-notes",
        "Retry payment (PR #168)",
        "Reconciliation (T-shop-20261223-billing)",
        "订单 123 元",
        "今天处理了 12000 条记录",
        "订单 123个",
        "2026-12-23 10:00",
        "订单退款（R-20261223-123abc），回归测试（E-20261223-abc123）",
    ] {
        assert!(identifier_problems(good).is_empty(), "{good}");
    }
    assert_eq!(
        identifier_problems("任务 T-123，证据 E-123，审批 R-123").len(),
        3
    );
    for bad in [
        "调用接口 `7004218` 获取报价",
        "API ID: 7004218",
        "|阶段|供应商接口|\n|---|---|\n|详情|**`7004218`**|",
    ] {
        assert_eq!(identifier_problems(bad).len(), 1);
    }
    for good in [
        "房型报价接口（`/quote`，**`7004218`**）",
        "20261223",
        "金额 | 数量\n---|---\n商品 | 7004218",
        "```\n接口 7004218\n```",
        "接口名称未核实（7004218）",
    ] {
        assert!(identifier_problems(good).is_empty(), "{good}");
    }
}

/// Only these presentation issues can be advisory. A new check blocks by default.
#[derive(Debug, PartialEq)]
pub(crate) enum Finding {
    Identifier(String),
    MissingHighlight(String),
    IntroductoryLead(String),
    MissingSection(String),
    Required(String),
}

impl Finding {
    pub(crate) fn presentation(&self) -> bool {
        matches!(
            self,
            Self::MissingHighlight(_) | Self::IntroductoryLead(_) | Self::MissingSection(_)
        )
    }

    pub(crate) fn message(self) -> String {
        match self {
            Self::Identifier(s)
            | Self::MissingHighlight(s)
            | Self::IntroductoryLead(s)
            | Self::MissingSection(s)
            | Self::Required(s) => s,
        }
    }
}

/// Exact repeated prose only. Keep numbers, punctuation and negations intact.
/// Never persist the text, the set or a fingerprint. None means unmeasured.
pub(crate) fn repeated_width(text: &str) -> Option<usize> {
    if text.len() > 65_536 {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    let mut repeated = 0;
    let prose = strip_fences(text);
    for block in paragraph_breaks().split(&prose) {
        let paragraph = block.trim();
        if paragraph.chars().take(16).count() < 16
            || paragraph.lines().any(|line| {
                let line = line.trim_start();
                line.starts_with('#')
                    || line.contains('|')
                    || structured().is_match(line)
                    || rule_line().is_match(line)
            })
        {
            continue;
        }
        if !seen.insert(paragraph) {
            repeated += width(paragraph);
        }
    }
    Some(repeated)
}

/// Problems with the shape of a report; empty when it is a pyramid. `cfg` or `budget` left out fall
/// back to the engineer's settings (and the built-in zeros), as the Python's `or` chains do.
pub fn lint(text: &str, cfg: Option<&ReportConfig>, budget: Option<i64>) -> Result<Vec<String>> {
    let loaded;
    let cfg = match cfg {
        Some(cfg) => cfg,
        None => {
            loaded = config::load_engineer()?.report;
            &loaded
        }
    };
    Ok(findings(text, cfg, budget)
        .into_iter()
        .map(Finding::message)
        .collect())
}

pub(crate) fn findings(text: &str, cfg: &ReportConfig, budget: Option<i64>) -> Vec<Finding> {
    let mut problems = Vec::new();
    let body = text.trim();
    if body.is_empty() {
        return vec![Finding::Required("the report is empty".to_string())];
    }
    problems.extend(
        identifier_problems(body)
            .into_iter()
            .map(Finding::Identifier),
    );
    let prose = strip_fences(body);
    let lead = lead_of(&prose);
    let lead_max = if cfg.lead_max_chars != 0 {
        cfg.lead_max_chars
    } else {
        200
    };
    if lead.is_empty() {
        problems.push(Finding::Required(
            "there is no opening paragraph: start with the conclusion".to_string(),
        ));
    } else {
        if width(&lead) as i64 > lead_max {
            problems.push(Finding::Required(format!(
                "the opening paragraph is {} characters; the conclusion must fit in {} — say the outcome \
                 first, move the detail below",
                width(&lead),
                lead_max
            )));
        }
        if lead.trim_end().ends_with(':') || lead.trim_end().ends_with('：') {
            problems.push(Finding::IntroductoryLead(
                "the opening paragraph introduces instead of concluding (it ends with a colon): state the outcome"
                    .to_string()));
        }
        if cfg.check_hedging {
            if let Some(found) = hedge().find(&lead) {
                problems.push(Finding::Required(format!(
                    "the opening conclusion hedges (\"{}\"): state verified facts directly and list anything unverified separately",
                    found.as_str()
                )));
            }
        }
    }
    // Below the conclusion each layer is a paragraph of its own: a wall of text is not a pyramid.
    let paragraph_max = lead_max * 3;
    let blocks: Vec<&str> = paragraph_breaks().split(&prose).collect();
    let lead_at = blocks
        .iter()
        .position(|block| !prose_lines(block).is_empty());
    for (index, block) in blocks.iter().enumerate() {
        if Some(index) == lead_at {
            continue; // the conclusion has its own, tighter limit
        }
        let kept = prose_lines(block);
        let Some(first) = kept.first() else {
            continue;
        };
        if structured().is_match(first) {
            continue;
        }
        let length = width(&kept.join("\n")) as i64;
        if length > paragraph_max {
            problems.push(Finding::Required(format!(
                "a paragraph runs {} characters; a layer is at most {} — split it, one idea per paragraph",
                length, paragraph_max
            )));
        }
    }
    let total_max = budget
        .filter(|budget| *budget != 0)
        .or(if cfg.max_chars != 0 {
            Some(cfg.max_chars)
        } else {
            None
        })
        .unwrap_or(6000);
    if width(&prose) as i64 > total_max {
        problems.push(Finding::Required(format!(
            "the report is {} characters; the budget is {} — cut narration, keep conclusions and evidence",
            width(&prose),
            total_max
        )));
    }
    let highlights = bold().find_iter(&prose).count() as i64;
    let most = if cfg.max_highlights != 0 {
        cfg.max_highlights
    } else {
        5
    };
    if highlights == 0 {
        problems.push(Finding::MissingHighlight(format!(
            "no key point is marked: put the 1–{} things the reader must not miss in **bold**",
            most
        )));
    } else if highlights > most {
        problems.push(Finding::Required(format!(
            "{} things are in bold; when everything is a key point nothing is — keep at most {}",
            highlights, most
        )));
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Env;
    use crate::util::TempDir;

    #[test]
    fn repeated_prose_excludes_structure_and_keeps_meaningful_differences() {
        let a = "预发环境已经更新，生产环境仍未更新。";
        let b = "预发环境已经更新，生产环境也已更新。";
        assert_eq!(
            repeated_width(&[a, b, a, a].join("\n\n")),
            Some(2 * width(a))
        );
        for item in [
            format!("> {a}"),
            format!("1. {a}"),
            format!("| {a} |"),
            format!("- {a}"),
            format!("~~~\n{a}\n~~~"),
            format!("# {a}"),
            "Short.".to_string(),
        ] {
            assert_eq!(
                repeated_width(&format!("{item}\n\n{item}")),
                Some(0),
                "{item}"
            );
        }
        assert_eq!(repeated_width(&"x".repeat(65537)), None);
    }

    fn limits() -> ReportConfig {
        ReportConfig {
            audience: String::new(),
            enforce_on_stop: true,
            advisory_reply_style: false,
            lint_over_chars: 800,
            lead_max_chars: 60,
            max_chars: 300,
            max_highlights: 3,
            check_hedging: true,
        }
    }

    fn lint_with(text: &str, budget: Option<i64>) -> Vec<String> {
        lint(text, Some(&limits()), budget).unwrap()
    }

    #[test]
    fn a_short_conclusion_with_a_key_point_passes() {
        assert_eq!(
            lint_with(
                "Retries are live and proven by **E-1**.\n\nDetails follow.",
                None
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn an_opening_paragraph_over_the_limit_is_reported_with_its_length() {
        let lead = format!("{} **x**", "a".repeat(70));
        let problems = lint_with(&lead, None);
        assert_eq!(problems.len(), 1, "{:?}", problems);
        assert!(problems[0].contains(&format!(
            "the opening paragraph is {} characters",
            lead.chars().count()
        )));
        assert!(problems[0].contains("must fit in 60"), "{}", problems[0]);
    }

    #[test]
    fn cjk_characters_count_double_against_the_lead() {
        assert_eq!(width("中文"), 4);
        assert_eq!(width("ＡＢ"), 4, "full-width Latin counts double too");
        assert_eq!(width("ab"), 2);
        let ascii_lead = format!("{} **x**", "a".repeat(32)); // 38 units
        let cjk_lead = format!("{} **x**", "重".repeat(32)); // 70 units
        assert_eq!(lint_with(&ascii_lead, None), Vec::<String>::new());
        let problems = lint_with(&cjk_lead, None);
        assert_eq!(problems.len(), 1, "{:?}", problems);
        assert!(problems[0].contains("is 70 characters"), "{}", problems[0]);
    }

    #[test]
    fn cjk_characters_count_double_against_the_total_budget() {
        let body = "Done. **x**\n\n";
        let filler = |unit: &str| vec![unit.repeat(50); 4].join("\n\n");
        assert_eq!(
            lint_with(&format!("{}{}", body, filler("a")), None),
            Vec::<String>::new()
        );
        let text = format!("{}{}", body, filler("试"));
        let problems = lint_with(&text, None);
        assert_eq!(problems.len(), 1, "{:?}", problems);
        assert!(
            problems[0].contains(&format!(
                "the report is {} characters; the budget is 300",
                width(&text)
            )),
            "{}",
            problems[0]
        );
    }

    #[test]
    fn an_opening_that_ends_with_a_colon_introduces_instead_of_concluding() {
        for lead in ["Here is what I did:", "结果如下："] {
            let problems = lint_with(&format!("{}\n\n- **one** thing", lead), None);
            assert_eq!(problems.len(), 1, "{:?}", problems);
            assert!(problems[0].contains("ends with a colon"), "{}", problems[0]);
        }
    }

    #[test]
    fn headings_and_rules_before_the_conclusion_are_skipped() {
        let text = "# Report\n\n---\n\nRetries are live. **E-1** proves it.\n\n## Changes\n\nA long section.";
        assert_eq!(lead_of(text), "Retries are live. **E-1** proves it.");
        assert_eq!(lint_with(text, None), Vec::<String>::new());
    }

    #[test]
    fn a_report_with_only_headings_has_no_opening_paragraph() {
        let problems = lint_with("# Report\n\n## Details\n\n---", None);
        assert!(problems
            .contains(&"there is no opening paragraph: start with the conclusion".to_string()));
    }

    #[test]
    fn a_report_without_a_bold_key_point_is_reported() {
        let problems = lint_with("Retries are live.\n\nNothing else to say.", None);
        assert_eq!(problems.len(), 1, "{:?}", problems);
        assert!(
            problems[0].contains("no key point is marked"),
            "{}",
            problems[0]
        );
        assert!(problems[0].contains("1–3"), "{}", problems[0]);
    }

    #[test]
    fn more_bold_key_points_than_allowed_are_reported() {
        let problems = lint_with("Done. **a** **b** __c__ __d__", None);
        assert_eq!(problems.len(), 1, "{:?}", problems);
        assert!(
            problems[0].contains("4 things are in bold"),
            "{}",
            problems[0]
        );
        assert!(problems[0].contains("keep at most 3"), "{}", problems[0]);
    }

    #[test]
    fn the_most_key_points_allowed_pass() {
        assert_eq!(
            lint_with("Done. **a** **b** __c__", None),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_report_over_its_budget_is_reported() {
        let text = format!("Done. **x**\n\n{}", vec!["b".repeat(100); 4].join("\n\n"));
        let problems = lint_with(&text, None);
        assert_eq!(problems.len(), 1, "{:?}", problems);
        assert!(
            problems[0].contains(&format!(
                "the report is {} characters; the budget is 300",
                text.chars().count()
            )),
            "{}",
            problems[0]
        );
    }

    #[test]
    fn a_paragraph_longer_than_three_conclusions_is_reported() {
        // The conclusion is 60 here, so a layer is 180.
        let problems = lint_with(&format!("Done. **x**\n\n{}", "b".repeat(181)), None);
        assert_eq!(problems.len(), 1, "{:?}", problems);
        assert!(
            problems[0].contains("a paragraph runs 181 characters"),
            "{}",
            problems[0]
        );
        assert!(problems[0].contains("at most 180"), "{}", problems[0]);
        assert_eq!(
            lint_with(&format!("Done. **x**\n\n{}", "b".repeat(180)), None),
            Vec::<String>::new()
        );
    }

    #[test]
    fn lists_tables_and_quotes_are_layers_not_walls() {
        let dir = TempDir::new("report-layers-").expect("scratch directory");
        let _env = Env::set(&[("HARNESS_HOME", dir.path().join("home").to_str().unwrap())]);
        let long = "b".repeat(700); // past the default layer of 600
        let lead = "Done. **x**\n\n";
        for layer in [
            format!("- {long}"),
            format!("1. {long}"),
            format!("> {long}"),
            format!("| {long} |"),
        ] {
            assert_eq!(
                lint(&format!("{lead}{layer}"), None, None).unwrap(),
                Vec::<String>::new(),
                "{}",
                layer
            );
        }
        let problems = lint(&format!("{lead}{long}"), None, None).unwrap();
        assert_eq!(problems.len(), 1, "{:?}", problems);
        assert!(
            problems[0].contains("a paragraph runs 700 characters"),
            "{}",
            problems[0]
        );
    }

    #[test]
    fn an_explicit_budget_overrides_the_configured_one() {
        let text = format!("Done. **x**\n\n{}", "b".repeat(100));
        assert_eq!(lint_with(&text, None), Vec::<String>::new());
        let problems = lint_with(&text, Some(50));
        assert_eq!(problems.len(), 1, "{:?}", problems);
        assert!(problems[0].contains("the budget is 50"), "{}", problems[0]);
    }

    #[test]
    fn code_fences_count_toward_neither_the_lead_the_budget_nor_the_key_points() {
        let fenced = format!("```\n{}\n```", "log line **not a key point**\n".repeat(40));
        let tilde = format!("~~~\n{} **a** **b** **c** **d**\n~~~\n", "x".repeat(500));
        let text = format!(
            "{}\nRetries are live. **E-1** proves it.\n\n{}",
            fenced, tilde
        );
        assert_eq!(lint_with(&text, None), Vec::<String>::new());
    }

    #[test]
    fn an_unterminated_fence_at_the_end_of_the_text_is_removed_too() {
        // The Python's `$` also matches just before a trailing newline, which stays in the prose.
        assert_eq!(strip_fences(&format!("~~~\n{}\n", "x".repeat(500))), "\n");
        assert_eq!(strip_fences(&format!("~~~\n{}", "x".repeat(500))), "");
    }

    #[test]
    fn an_empty_report_is_reported() {
        assert_eq!(
            lint_with(" \n\n\t", None),
            vec!["the report is empty".to_string()]
        );
    }

    #[test]
    fn the_engineer_settings_set_the_limits_when_none_are_given() {
        let dir = TempDir::new("report-cfg-").expect("scratch directory");
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let _env = Env::set(&[("HARNESS_HOME", home.to_str().expect("utf-8 path"))]);
        let text = "Retries are live and proven. **E-1**";
        assert_eq!(
            lint(text, None, None).unwrap(),
            Vec::<String>::new(),
            "the defaults: lead 200, a layer of 600, 5 highlights"
        );
        crate::util::atomic_write(
            &crate::testutil::engineer_dir(&home, "default").join("engineer.toml"),
            "[report]\nlead_max_chars = 10\n",
            0o600,
        )
        .unwrap();
        config::forget();
        let problems = lint(text, None, None).unwrap();
        assert_eq!(problems.len(), 1, "{:?}", problems);
        assert!(problems[0].contains("must fit in 10"), "{}", problems[0]);
    }

    #[test]
    fn every_alias_names_a_known_audience() {
        for (alias, target) in ALIASES {
            assert!(find_audience(target).is_some(), "{}", target);
            assert_eq!(audience(alias).unwrap(), *target);
        }
    }

    #[test]
    fn every_audience_name_stands_for_itself() {
        for (name, _) in AUDIENCES {
            assert_eq!(audience(name).unwrap(), *name);
        }
    }

    #[test]
    fn audience_names_ignore_case_and_surrounding_space() {
        assert_eq!(audience("  QA ").unwrap(), "quality");
        assert_eq!(audience("Programmer").unwrap(), "programmer");
        assert_eq!(audience("PM").unwrap(), "product-logic");
    }

    #[test]
    fn an_unknown_audience_is_refused_naming_the_choices() {
        let error = audience("investor").unwrap_err();
        for (name, _) in AUDIENCES {
            assert!(error.message.contains(name), "{}", error.message);
        }
        assert_eq!(
            error.message,
            "unknown audience 'investor' (one of: programmer, architect, quality, lead, \
            product-logic, product-design, visual, business)"
        );
        assert!(audience("").is_err());
    }

    #[test]
    fn every_audience_gets_a_skeleton_with_its_reader_budget_and_shape() {
        let dir = TempDir::new("report-skel-").expect("scratch directory");
        let _env = Env::set(&[("HARNESS_HOME", dir.path().join("home").to_str().unwrap())]);
        for (key, audience) in AUDIENCES {
            let text = skeleton(key, None).unwrap();
            let text = text.as_str();
            let lines: Vec<&str> = text.split('\n').collect();
            assert_eq!(
                lines[0],
                format!("# Report for: {} — {}", key, audience.who),
                "{}",
                key
            );
            assert!(
                lines.contains(&&*format!("They need {}.", audience.need)),
                "{}",
                key
            );
            assert!(
                text.contains(&format!("Budget: {} characters in all;", audience.budget)),
                "{}",
                key
            );
            assert!(lines.contains(&"## Shape"), "{}", key);
            for section in audience.sections {
                assert!(
                    lines.contains(&&*format!("- {}", section)),
                    "{}: {}",
                    key,
                    section
                );
            }
            assert_eq!(
                *lines.last().unwrap(),
                format!("Check the result with `harness report lint <file> --for {key}` before you send it."),
                "{}",
                key
            );
            assert!(!text.contains("Facts on record"), "{}", key);
        }
    }

    #[test]
    fn every_skeleton_opens_its_shape_with_the_conclusion() {
        let dir = TempDir::new("report-shape-").expect("scratch directory");
        let _env = Env::set(&[("HARNESS_HOME", dir.path().join("home").to_str().unwrap())]);
        for (key, _) in AUDIENCES {
            let text = skeleton(key, None).unwrap();
            let lines: Vec<&str> = text.split('\n').collect();
            let first = lines[lines.iter().position(|line| *line == "## Shape").unwrap() + 1];
            assert!(first.starts_with("- **Conclusion**"), "{}: {}", key, first);
        }
    }

    #[test]
    fn an_alias_gets_the_same_skeleton_as_its_audience() {
        let dir = TempDir::new("report-alias-").expect("scratch directory");
        let _env = Env::set(&[("HARNESS_HOME", dir.path().join("home").to_str().unwrap())]);
        assert_eq!(
            skeleton("boss", None).unwrap(),
            skeleton("lead", None).unwrap()
        );
        assert_eq!(
            skeleton("UX", None).unwrap(),
            skeleton("product-design", None).unwrap()
        );
    }

    #[test]
    fn the_skeleton_states_the_engineers_lead_and_highlight_limits() {
        let dir = TempDir::new("report-limits-").expect("scratch directory");
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let _env = Env::set(&[("HARNESS_HOME", home.to_str().unwrap())]);
        crate::util::atomic_write(
            &crate::testutil::engineer_dir(&home, "default").join("engineer.toml"),
            "[report]\nlead_max_chars = 120\nmax_highlights = 4\n",
            0o600,
        )
        .unwrap();
        config::forget();
        let text = skeleton("programmer", None).unwrap();
        assert!(
            text.contains("the first paragraph is the conclusion, at most 120."),
            "{}",
            text
        );
        assert!(text.contains("(at most 4)"), "{}", text);
    }

    #[test]
    fn an_unknown_audience_has_no_skeleton() {
        let dir = TempDir::new("report-none-").expect("scratch directory");
        let _env = Env::set(&[("HARNESS_HOME", dir.path().join("home").to_str().unwrap())]);
        assert!(skeleton("investor", None).is_err());
    }

    #[test]
    fn the_skeleton_carries_the_facts_on_record_for_the_task() {
        let dir = TempDir::new("report-facts-").expect("scratch directory");
        let _env = Env::set(&[("HARNESS_HOME", dir.path().join("home").to_str().unwrap())]);
        let facts = Facts {
            record: vec!["Decided: jitter → yes (Li Si)".to_string()],
            task: Some(TaskFacts {
                id: "T-1".to_string(),
                title: "Add retry".to_string(),
                state: "active".to_string(),
                goal: "Payments survive a flaky gateway".to_string(),
                summary: "Retries are live".to_string(),
            }),
            results: vec![
                DoDFacts {
                    id: "D1".to_string(),
                    text: "Three attempts with jitter".to_string(),
                    status: "pass".to_string(),
                    evidence: "E-1".to_string(),
                    detail: String::new(),
                },
                DoDFacts {
                    id: "D2".to_string(),
                    text: "Idempotency reviewed".to_string(),
                    status: "fail".to_string(),
                    evidence: String::new(),
                    detail: "exit 3 — `make idem`\nlast lines".to_string(),
                },
            ],
            evidence: vec![EvidenceFacts {
                id: "E-1".to_string(),
                exit_code: Some(0),
                label: "verify".to_string(),
                command: "echo ok".to_string(),
            }],
            change: Some("1 file changed, 1 insertion(+)".to_string()),
        };
        let text = skeleton("lead", Some(&facts)).unwrap();
        let lines: Vec<&str> = text.split('\n').collect();
        assert!(lines.contains(&"## Facts on record (use these; do not restate from memory)"));
        for expected in [
            "- Task: Add retry (T-1) [active]",
            "- Goal: Payments survive a flaky gateway",
            "- Conclusion on record: Retries are live",
            "- Decided: jitter → yes (Li Si)",
            "- DoD D1: PASS — Three attempts with jitter [E-1]",
            "- DoD D2: FAIL — Idempotency reviewed — exit 3 — `make idem` last lines",
            "- Evidence: verify — `echo ok` (E-1) exit 0",
            "- Change: 1 file changed, 1 insertion(+)",
        ] {
            assert!(
                lines.contains(&expected),
                "{}\nnot in {:#?}",
                expected,
                lines
            );
        }
    }

    #[test]
    fn a_skeleton_without_a_task_has_no_facts_section() {
        let dir = TempDir::new("report-notask-").expect("scratch directory");
        let _env = Env::set(&[("HARNESS_HOME", dir.path().join("home").to_str().unwrap())]);
        let bare = Facts {
            task: None,
            ..Facts::default()
        };
        assert!(!skeleton("lead", Some(&bare))
            .unwrap()
            .contains("Facts on record"));
    }

    #[test]
    fn hedging_in_the_opening_conclusion_is_flagged_in_english_and_chinese() {
        for sample in [
            "Retries probably work now. **E-1**",
            "Migration is mostly done. **E-1**",
            "功能基本完成，**E-1**。",
            "改动应该没问题，**E-1**。",
        ] {
            let problems = lint_with(sample, None);
            assert!(
                problems.iter().any(|p| p.contains("conclusion hedges")),
                "expected hedge finding for {:?}, got {:?}",
                sample,
                problems
            );
        }
        // Disabling check_hedging skips the hedge check.
        let mut cfg = limits();
        cfg.check_hedging = false;
        assert_eq!(
            lint("Retries probably work now. **E-1**", Some(&cfg), None).unwrap(),
            Vec::<String>::new()
        );
    }

    /// The notes a section carries beside its numbers, filled in.
    const NOTES: &str = "- Reproduce: make bench, 100 requests, Linux, 5 runs\n- Evidence: commits abc123 and def456, benchmark output in this PR\n- Limits: warm cache only";
    /// The header of a Before / After table, with the separator row under it.
    const HEAD: &str = "| Metric | Unit | Before | After |\n| --- | --- | --- | --- |";
    /// One filled row.
    const ROW: &str = "| median runtime | ms | 40 | 25 |";

    /// A pull request body whose `## Before / After` section is `section`.
    fn body(section: &str) -> String {
        format!("Summary.\n\n## Before / After\n\n{section}\n")
    }

    /// The list the table replaces, carrying the same numbers and notes.
    fn list_section(notes: &str) -> String {
        format!("- Metric: median runtime\n- Unit: ms\n- Before: 40\n- After: 25\n{notes}")
    }

    #[test]
    fn behavior_needs_outcomes_and_only_measurements_need_numbers_and_notes() {
        let behavior = "| Scenario | Before | After |\n| --- | --- | --- |\n| Cite a merged PR | Stop blocks | Stop allows |";
        let metric = format!("{HEAD}\n{ROW}");
        for valid in [
            behavior.to_string(),
            behavior.replace("Scenario", "场景"),
            format!("{behavior}\n\n{metric}\n\n{NOTES}"),
        ] {
            assert!(lint_measurements(&body(&valid)).is_empty(), "{valid}");
        }
        for invalid in [
            behavior.replace("Stop allows", ""),
            behavior.replace("Cite a merged PR", "<user action>"),
            format!("{behavior}\n\n{behavior}"),
            format!("{metric}\n\n{behavior}\n\n{NOTES}"),
            format!("{behavior}\n\n{metric}"),
            format!("{behavior}\n\n{metric}\n\n{NOTES}").replace("25 |", "faster |"),
        ] {
            assert!(!lint_measurements(&body(&invalid)).is_empty(), "{invalid}");
        }
    }

    #[test]
    fn the_template_is_the_table_the_lint_reads() {
        let mut headers = PR_MEASUREMENTS
            .lines()
            .filter(|line| line.ends_with("After |"));
        assert_eq!(table_cells(headers.next().unwrap()), SCENARIO_COLUMNS);
        let header = headers.next().unwrap();
        assert_eq!(
            table_cells(header),
            INLINE_COLUMNS.to_vec(),
            "the template's columns are the columns the lint asks for"
        );
        let notes: Vec<&str> = PR_MEASUREMENTS
            .lines()
            .filter_map(|line| line.strip_prefix("- "))
            .filter_map(|line| line.split_once(':').map(|(name, _)| name))
            .collect();
        assert_eq!(notes, SECTION_NOTES.to_vec(), "the notes beside the table");
        // Printed, it is a form still to fill in: every field is asked for.
        let problems = lint_measurements(PR_MEASUREMENTS);
        for field in INLINE_COLUMNS
            .iter()
            .chain(SCENARIO_COLUMNS.iter())
            .chain(SECTION_NOTES.iter())
        {
            assert!(
                problems
                    .iter()
                    .any(|problem| problem.starts_with("Before / After 1: ")
                        && problem.ends_with(&format!("fill in `{field}`"))),
                "{field}: {problems:?}"
            );
        }
    }

    #[test]
    fn a_filled_table_passes_and_each_metric_is_a_row() {
        assert_eq!(
            lint_measurements(&body(&format!("{HEAD}\n{ROW}\n\n{NOTES}"))),
            Vec::<String>::new()
        );
        let two = format!("{HEAD}\n{ROW}\n| peak memory | MB | 512 | 300 |\n\n{NOTES}");
        assert_eq!(lint_measurements(&body(&two)), Vec::<String>::new());
    }

    #[test]
    fn inline_units_keep_measurement_checks() {
        let table = "| Metric | Before | After |\n| --- | ---: | ---: |\n| Runtime | 120s | 45s |";
        let valid = body(&format!("{table}\n\n{NOTES}"));
        assert!(lint_measurements(&valid).is_empty());
        assert!(!lint_measurements(&body(table)).is_empty());
        for invalid in [
            valid.replace("120s", ""),
            valid.replace("45s", "faster"),
            valid.replace("120s", "unavailable"),
            valid
                .replace("120s", "unavailable — new workload")
                .replace("45s", "45s, 30% faster"),
        ] {
            assert!(!lint_measurements(&invalid).is_empty(), "{invalid}");
        }
    }

    #[test]
    fn a_table_missing_a_field_or_its_unit_is_reported() {
        // A cell left empty.
        let problems = lint_measurements(&body(&format!(
            "{HEAD}\n| median runtime |  | 40 | 25 |\n\n{NOTES}"
        )));
        assert_eq!(
            problems,
            vec!["Before / After 1: row 1: fill in `Unit`".to_string()]
        );
        // The notes left out altogether.
        let problems = lint_measurements(&body(&format!("{HEAD}\n{ROW}")));
        for note in SECTION_NOTES {
            assert!(
                problems.contains(&format!("Before / After 1: expected one `{note}` line")),
                "{note}: {problems:?}"
            );
        }
    }

    #[test]
    fn a_table_of_the_wrong_shape_is_reported() {
        let cases = [
            (
                format!("| Metric | Unit | Before | After | Notes |\n| --- | --- | --- | --- | --- |\n| median runtime | ms | 40 | 25 | x |\n\n{NOTES}"),
                "needs 4 columns (Metric, Unit, Before, After), found 5",
            ),
            (
                format!("| Metric | Unit | Old | New |\n| --- | --- | --- | --- |\n| median runtime | ms | 40 | 25 |\n\n{NOTES}"),
                "needs the columns Metric, Unit, Before, After, found Metric, Unit, Old, New",
            ),
            (
                format!("{HEAD}\n| median runtime | ms | 40 |\n\n{NOTES}"),
                "row 1 of the Before / After table has 3 cells, expected 4",
            ),
            (
                format!("| Metric | Unit | Before | After |\n{ROW}\n\n{NOTES}"),
                "needs a separator row",
            ),
            (
                format!("{HEAD}\n\n{NOTES}"),
                "needs at least one data row",
            ),
        ];
        for (section, expected) in cases {
            let problems = lint_measurements(&body(&section));
            assert_eq!(problems.len(), 1, "{expected}: {problems:?}");
            assert!(problems[0].contains(expected), "{expected}: {problems:?}");
        }
    }

    #[test]
    fn a_table_without_a_baseline_may_not_claim_a_gain() {
        let row = "| median runtime | ms | unavailable — first sample | 25 |";
        let no_gain = "row 1: say why Before is unavailable and make no gain claim";
        // A reason, and nothing that claims a gain.
        assert_eq!(
            lint_measurements(&body(&format!("{HEAD}\n{row}\n\n{NOTES}"))),
            Vec::<String>::new()
        );
        // A gain claimed in the summary of a pull request with one comparison.
        let problems = lint_measurements(&format!(
            "25% faster overall.\n\n## Before / After\n\n{HEAD}\n{row}\n\n{NOTES}\n"
        ));
        assert!(
            problems.contains(&format!("Before / After 1: {no_gain}")),
            "{problems:?}"
        );
        // A gain claimed in the row itself, or in the notes every row shares.
        let in_row =
            format!("{HEAD}\n| median runtime | ms | unavailable — 20% faster | 25 |\n\n{NOTES}");
        let in_notes = format!(
            "{HEAD}\n{row}\n\n{}",
            NOTES.replace("warm cache only", "warm cache only, 10% faster overall")
        );
        for section in [in_row, in_notes] {
            let problems = lint_measurements(&body(&section));
            assert!(
                problems.contains(&format!("Before / After 1: {no_gain}")),
                "{section}: {problems:?}"
            );
        }
        // With two comparisons each is judged on its own row: a gain beside a baseline is that row's.
        let two = format!("{HEAD}\n{row}\n| peak memory | MB | 512 | 300, 10% lower |\n\n{NOTES}");
        assert_eq!(lint_measurements(&body(&two)), Vec::<String>::new());
        // No reason at all.
        let problems = lint_measurements(&body(&format!(
            "{HEAD}\n| median runtime | ms | unavailable | 25 |\n\n{NOTES}"
        )));
        assert!(
            problems.contains(&format!("Before / After 1: {no_gain}")),
            "{problems:?}"
        );
    }

    #[test]
    fn evidence_that_only_the_machine_can_open_is_reported_in_either_form() {
        let expected = "Before / After 1: include the result and source in the PR alongside any local references";
        for evidence in ["E-123, E-456", "chat only", "/tmp/run.log", "聊天记录"] {
            let notes = NOTES.replace(
                "commits abc123 and def456, benchmark output in this PR",
                evidence,
            );
            let table = lint_measurements(&body(&format!("{HEAD}\n{ROW}\n\n{notes}")));
            assert!(
                table.contains(&expected.to_string()),
                "{evidence}: {table:?}"
            );
            let list = lint_measurements(&body(&list_section(&notes)));
            assert!(list.contains(&expected.to_string()), "{evidence}: {list:?}");
        }
    }

    #[test]
    fn the_list_the_table_replaces_is_still_read() {
        assert_eq!(
            lint_measurements(&body(&list_section(NOTES))),
            Vec::<String>::new(),
            "a pull request written before the table stays green"
        );
        for (from, to, expected) in [
            ("- Unit: ms\n", "", "expected one `Unit` line"),
            (
                "Before: 40",
                "Before: unavailable — 20% faster",
                "say why Before is unavailable and make no gain claim",
            ),
            (
                "After: 25",
                "After: faster",
                "give the measured number for `After`",
            ),
        ] {
            let section = list_section(NOTES).replace(from, to);
            let problems = lint_measurements(&body(&section));
            assert!(
                problems.iter().any(|problem| problem.contains(expected)),
                "{from:?} -> {to:?}: {problems:?}"
            );
        }
    }

    #[test]
    fn prose_after_the_table_is_not_read_as_a_row() {
        let section = format!("{HEAD}\n{ROW}\nA sentence right under the table.\n\n{NOTES}");
        assert_eq!(lint_measurements(&body(&section)), Vec::<String>::new());
        let wide = format!("{HEAD}\n| median runtime | ms | 40 | 25 | extra |\n\n{NOTES}");
        let problems = lint_measurements(&body(&wide));
        assert!(
            problems.contains(
                &"Before / After 1: row 1 of the Before / After table has 5 cells, expected 4"
                    .to_string()
            ),
            "{problems:?}"
        );
    }

    #[test]
    fn one_section_gives_its_numbers_one_way() {
        let mixed = format!("{HEAD}\n{ROW}\n\n- Metric: median runtime\n{NOTES}");
        let problems = lint_measurements(&body(&mixed));
        assert!(
            problems.contains(&"Before / After 1: the table already gives `Metric`: keep the comparison in the table or in a list, not in both".to_string()),
            "{problems:?}"
        );
        let two_tables =
            format!("{HEAD}\n{ROW}\n\n{HEAD}\n| peak memory | MB | 512 | 300 |\n\n{NOTES}");
        let problems = lint_measurements(&body(&two_tables));
        assert!(
            problems.contains(
                &"Before / After 1: use at most one scenario table followed by one metric table"
                    .to_string()
            ),
            "{problems:?}"
        );
        assert_eq!(
            lint_measurements("Summary only.\n"),
            vec!["missing ## Before / After (print it with `harness report --pr`)".to_string()]
        );
    }
}
