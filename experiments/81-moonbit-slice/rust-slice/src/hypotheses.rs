// From rust/src/hypotheses.rs, for no task in hand.
use std::sync::OnceLock;

use regex::Regex;

/// The section on the root cause in a report or a handoff. `None` when it is absent or holds nothing.
fn cause_in(text: &str) -> Option<String> {
    static HEAD: OnceLock<Regex> = OnceLock::new();
    let head = HEAD.get_or_init(|| Regex::new(r"(?i)^#{1,4}\s*(?:root cause|根因|根本原因)\s*$").expect("headings"));
    let template = include_str!("../../../../rust/data/templates/rca.md");
    let mut inside = false;
    let mut held = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.trim_start_matches('#').starts_with(' ') && line.starts_with('#') {
            inside = head.is_match(line);
        } else if inside && !line.is_empty() && !line.starts_with('_') && !template.lines().any(|printed| printed.trim() == line) {
            held.push(line);
        }
    }
    (!held.is_empty()).then(|| held.join(" "))
}

/// What is wrong with the root cause `text` states: it cites hypotheses, and each of them is confirmed.
/// `None` when it states none, or says that it is not known.
pub fn problem(text: &str) -> Option<String> {
    static CITED: OnceLock<Regex> = OnceLock::new();
    static UNKNOWN: OnceLock<Regex> = OnceLock::new();
    let cause = cause_in(text)?;
    let unknown = UNKNOWN.get_or_init(|| Regex::new(r"(?i)^\W*(?:unknown|not known|not found|none found|未知|未查清|没查清|尚未|还没)").expect("words"));
    if unknown.is_match(&cause) {
        return None;
    }
    let cited = CITED.get_or_init(|| Regex::new(r"\bH\d+\b").expect("ids"));
    let mut ids: Vec<&str> = cited.find_iter(&cause).map(|found| found.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Some("the root cause cites no hypothesis. Cite the confirmed one (`H1`), or write `Unknown:` and what is still open".to_string());
    }
    let wrong: Vec<String> = ids.iter().map(|id| format!("{id} is not on record (no task in hand: `-t <task>`)")).collect();
    (!wrong.is_empty()).then(|| format!("the root cause rests on what is not confirmed: {}. Confirm it with two runs (`harness hypothesis confirm`), or move it to what stays open", wrong.join("; ")))
}
