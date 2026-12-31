//! Sensitive content before a task bundle leaves the machine (#235).
//!
//! A bundle carries the task record, the handoff, the asks, the commands and the logs of the
//! evidence it references. Any of those can hold a phone number, an ID card number or a key that
//! was pasted or printed by accident. [`scan_text`] and [`scan_value`] read text and JSON values
//! and return [`Finding`]s: the kind of thing found and where it is — never the value itself, so
//! that a refusal cannot become the leak it prevents.
//!
//! What is looked for:
//!
//! * a mainland China mobile number (`1[3-9]` followed by nine digits, with or without `86`);
//! * an 18-digit mainland China resident ID (a plausible birth date in it);
//! * a private key (`-----BEGIN … PRIVATE KEY-----`);
//! * keys with a known prefix: `AKIA…` (AWS), `sk-…` (API keys), `sk_live_…` / `sk_test_…`
//!   (Stripe), `ghp_…` (GitHub), `xox…-…` (Slack), `AIza…` (Google), a JSON Web Token;
//! * a high-entropy token: 32 or more characters of letters, digits, `+`, `/`, `=`, `_`, `-`, with
//!   upper case, lower case and a digit, that is not pure hex, not a path, and has at least 4.5 bits
//!   of entropy per character below 40 characters (4.2 from 40 up).
//!
//! Base64 runs inside the text are decoded and read too, so a number or key printed through
//! `base64` is found; a run that decodes to ordinary text is read as that text instead of being
//! taken for a random token.
//!
//! What is **not** looked for is written in `docs/cli.md` under "What the check does not find":
//! names, addresses, e-mail addresses, bank cards, numbers and IDs outside mainland China, legacy
//! 15-digit IDs, secrets that match no shape (a password in a sentence, a key split across lines),
//! encrypted or compressed data, and anything the bundle does not carry.
use std::collections::HashSet;
use std::ops::Range;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::util;

/// One place where something that looks sensitive was found. The value itself is not kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// `S-` and twelve hex characters: what `--allow-sensitive` names.
    pub id: String,
    /// The kind: `cn-phone`, `cn-id`, `private-key`, `aws-access-key`, `api-key`, `jwt`, …
    pub pattern: String,
    /// The kind in words, for the person reading the refusal.
    pub label: String,
    /// Where it is: a field path (`task.dod[0].check`), or `<file> line N`.
    pub place: String,
}

struct Pattern {
    id: &'static str,
    label: &'static str,
    regex: Regex,
    boundary: bool,
}

fn compile(text: &str) -> Regex {
    Regex::new(text).expect("a sensitive-content pattern compiles")
}

fn patterns() -> &'static [Pattern] {
    static PATTERNS: OnceLock<Vec<Pattern>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        vec![
            Pattern {
                id: "private-key",
                label: "private key (PEM)",
                regex: compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY[A-Z ]*-----"),
                boundary: false,
            },
            Pattern {
                id: "aws-access-key",
                label: "AWS access key id",
                regex: compile(r"(?:AKIA|ASIA|AIDA|AROA|AIPA|ANPA|ANVA)[0-9A-Z]{16}"),
                boundary: true,
            },
            Pattern {
                id: "api-key",
                label: "API key (sk-…)",
                regex: compile(r"sk-[A-Za-z0-9_-]{16,}"),
                boundary: true,
            },
            Pattern {
                id: "stripe-key",
                label: "Stripe secret key",
                regex: compile(r"sk_(?:live|test)_[A-Za-z0-9]{16,}"),
                boundary: true,
            },
            Pattern {
                id: "github-token",
                label: "GitHub token",
                regex: compile(r"gh[pousr]_[A-Za-z0-9]{20,}"),
                boundary: true,
            },
            Pattern {
                id: "slack-token",
                label: "Slack token",
                regex: compile(r"xox[abprs]-[A-Za-z0-9-]{10,}"),
                boundary: true,
            },
            Pattern {
                id: "google-api-key",
                label: "Google API key",
                regex: compile(r"AIza[0-9A-Za-z_-]{35}"),
                boundary: true,
            },
            Pattern {
                id: "jwt",
                label: "JSON Web Token",
                regex: compile(r"eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}"),
                boundary: true,
            },
        ]
    })
}

fn phone_regex() -> &'static Regex {
    static PHONE: OnceLock<Regex> = OnceLock::new();
    PHONE.get_or_init(|| compile(r"(?:86)?1[3-9][0-9]{9}"))
}

fn id_regex() -> &'static Regex {
    static ID: OnceLock<Regex> = OnceLock::new();
    ID.get_or_init(|| compile(r"[1-9][0-9]{16}[0-9Xx]"))
}

fn wordish(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn at_boundary(text: &str, start: usize, end: usize) -> bool {
    !wordish(text[..start].chars().next_back()) && !wordish(text[end..].chars().next())
}

/// A plausible 18-digit mainland China resident ID: `YYYYMMDD` in the middle, a real date.
fn plausible_cn_id(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 18 {
        return false;
    }
    let Ok(year) = text[6..10].parse::<u32>() else {
        return false;
    };
    let Ok(month) = text[10..12].parse::<u32>() else {
        return false;
    };
    let Ok(day) = text[12..14].parse::<u32>() else {
        return false;
    };
    (1900..=2099).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)
}

fn entropy(text: &str) -> f64 {
    let mut counts = [0usize; 256];
    let mut total = 0usize;
    for byte in text.bytes() {
        counts[byte as usize] += 1;
        total += 1;
    }
    if total == 0 {
        return 0.0;
    }
    let total = total as f64;
    counts
        .iter()
        .filter(|&&count| count > 0)
        .map(|&count| {
            let p = count as f64 / total;
            -p * p.log2()
        })
        .sum()
}

fn token_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=' | b'_' | b'-')
}

/// A token no ordinary text produces: mixed case and digits, not hex, not a path, high entropy.
/// A slug such as a task id (`T-demo-…-add-retry`) has too few upper-case letters to count.
fn high_entropy_token(run: &str) -> bool {
    if run.len() < 32 || run.starts_with('/') {
        return false;
    }
    let (mut lower, mut upper, mut digit, mut hex) = (0usize, 0usize, 0usize, true);
    for ch in run.chars() {
        if ch.is_ascii_lowercase() {
            lower += 1;
        }
        if ch.is_ascii_uppercase() {
            upper += 1;
        }
        if ch.is_ascii_digit() {
            digit += 1;
        }
        if !ch.is_ascii_hexdigit() {
            hex = false;
        }
    }
    if lower == 0 || upper == 0 || digit == 0 || hex {
        return false;
    }
    let len = run.len() as f64;
    if (lower as f64) / len < 0.2 || (upper as f64) / len < 0.2 {
        return false;
    }
    let score = entropy(run);
    if run.len() < 40 {
        score >= 4.5
    } else {
        score >= 4.2
    }
}

/// Decode a run of base64 (standard or URL-safe, padding optional) without caring what it is.
fn decode_base64(run: &str) -> Option<Vec<u8>> {
    if run.len() < 8 {
        return None;
    }
    if !run
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_'))
    {
        return None;
    }
    let normalized: String = run
        .chars()
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            other => other,
        })
        .collect();
    let trimmed = normalized.trim_end_matches('=');
    if trimmed.len() % 4 == 1 {
        return None;
    }
    let mut padded = trimmed.to_string();
    while padded.len() % 4 != 0 {
        padded.push('=');
    }
    crate::bundle::base64_decode(&padded).ok()
}

/// The decoded bytes as text, when they read as text: printable ASCII or CJK, with almost no
/// control bytes. A run of ordinary letters that happens to be valid base64 is not text.
fn as_text(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 4 {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let total = text.chars().count();
    if total == 0 {
        return None;
    }
    let readable = text
        .chars()
        .filter(|c| {
            c.is_ascii_graphic()
                || *c == ' '
                || matches!(c, '\n' | '\r' | '\t')
                || ('\u{4e00}'..='\u{9fff}').contains(c)
                || ('\u{3000}'..='\u{303f}').contains(c)
                || ('\u{ff00}'..='\u{ffef}').contains(c)
        })
        .count();
    if (readable as f64) / (total as f64) < 0.95 {
        return None;
    }
    Some(text.to_string())
}

fn record(
    findings: &mut Vec<Finding>,
    seen: &mut HashSet<String>,
    pattern: &str,
    label: &str,
    place: &str,
    matched: &str,
) {
    let id = format!(
        "S-{}",
        util::digest(&format!("{pattern}\0{place}\0{matched}"), 12)
    );
    if seen.insert(id.clone()) {
        findings.push(Finding {
            id,
            pattern: pattern.to_string(),
            label: label.to_string(),
            place: place.to_string(),
        });
    }
}

/// What a listed shape was found as: its kind, the kind in words, and the bytes it takes up.
type Shape = (&'static str, &'static str, Range<usize>);

/// Every listed kind in `text` that has a shape of its own; a high-entropy token has none.
fn shapes_in(text: &str) -> Vec<Shape> {
    let mut found = Vec::new();
    for pattern in patterns() {
        for hit in pattern.regex.find_iter(text) {
            if !pattern.boundary || at_boundary(text, hit.start(), hit.end()) {
                found.push((pattern.id, pattern.label, hit.range()));
            }
        }
    }
    for hit in phone_regex().find_iter(text) {
        if at_boundary(text, hit.start(), hit.end()) {
            found.push(("cn-phone", "mainland China mobile number", hit.range()));
        }
    }
    for hit in id_regex().find_iter(text) {
        if at_boundary(text, hit.start(), hit.end()) && plausible_cn_id(hit.as_str()) {
            found.push(("cn-id", "mainland China resident ID number", hit.range()));
        }
    }
    found
}

/// The runs of token characters in `text`: what base64 and high-entropy tokens are made of.
fn runs(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let bytes = text.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = at + bytes[at..].iter().position(|byte| token_char(*byte))?;
        let length = bytes[start..].iter().position(|byte| !token_char(*byte));
        at = length.map_or(bytes.len(), |length| start + length);
        Some(start..at)
    })
}

fn overlaps(one: &Range<usize>, other: &Range<usize>) -> bool {
    one.start < other.end && one.end > other.start
}

/// Where in `text` the listed kinds are, in order and apart from each other: for a caller that takes them out
/// instead of refusing. Of a private key it is the first line; base64 is not looked into.
pub fn spans(text: &str) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = shapes_in(text)
        .into_iter()
        .map(|(_, _, span)| span)
        .collect();
    let tokens = runs(text).filter(|run| high_entropy_token(&text[run.clone()]));
    let apart: Vec<Range<usize>> = tokens
        .filter(|run| !found.iter().any(|span| overlaps(run, span)))
        .collect();
    found.extend(apart);
    found.sort_by_key(|span| (span.start, std::cmp::Reverse(span.end)));
    found.dedup_by(|later, kept| {
        let within = overlaps(later, kept);
        if within {
            kept.end = kept.end.max(later.end);
        }
        within
    });
    found
}

fn scan_line(
    place: &str,
    line_no: usize,
    line: &str,
    findings: &mut Vec<Finding>,
    seen: &mut HashSet<String>,
    decoded: bool,
) {
    let suffix = if decoded { " (base64)" } else { "" };
    let at = format!("{place} line {line_no}{suffix}");
    let direct = shapes_in(line);
    for (kind, label, span) in &direct {
        record(findings, seen, kind, label, &at, &line[span.clone()]);
    }

    // Runs of token characters: base64 to decode, and candidate high-entropy tokens.
    for span in runs(line) {
        let run = &line[span.clone()];
        if !decoded {
            if let Some(inner) = decode_base64(run).and_then(|bytes| as_text(&bytes)) {
                if !inner.trim().is_empty() {
                    scan_line(place, line_no, &inner, findings, seen, true);
                    continue;
                }
            }
        }
        let known = direct.iter().any(|(_, _, shape)| overlaps(&span, shape));
        if !known && high_entropy_token(run) {
            record(
                findings,
                seen,
                "high-entropy-token",
                "high-entropy token",
                &at,
                run,
            );
        }
    }
}

/// Scan `text` line by line, under `place` (a field path or a file name). Findings are appended;
/// the value found is never stored.
pub fn scan_text(place: &str, text: &str, findings: &mut Vec<Finding>) {
    let mut seen: HashSet<String> = findings.iter().map(|finding| finding.id.clone()).collect();
    for (index, line) in text.lines().enumerate() {
        scan_line(place, index + 1, line, findings, &mut seen, false);
    }
}

/// Scan every string in a JSON value, naming each by its path (`task.dod[0].check`).
pub fn scan_value(path: &str, value: &Value, findings: &mut Vec<Finding>) {
    match value {
        Value::String(text) => scan_text(path, text, findings),
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                scan_value(&format!("{path}[{index}]"), item, findings);
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                let child = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                scan_value(&child, item, findings);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(text: &str) -> Vec<Finding> {
        let mut findings = Vec::new();
        scan_text("field", text, &mut findings);
        findings
    }

    fn patterns_of(findings: &[Finding]) -> Vec<&str> {
        findings.iter().map(|f| f.pattern.as_str()).collect()
    }

    #[test]
    fn each_listed_kind_is_found_and_the_value_is_not_kept() {
        for (text, pattern, needle) in [
            ("call 13800000000 now", "cn-phone", "13800000000"),
            ("+8613800000000", "cn-phone", "13800000000"),
            ("id 11010519491231002X", "cn-id", "11010519491231002X"),
            ("-----BEGIN RSA PRIVATE KEY-----", "private-key", "BEGIN"),
            (
                "key AKIAIOSFODNN7EXAMPLE here",
                "aws-access-key",
                "AKIAIOSFODNN7EXAMPLE",
            ),
            (
                "sk-ant-THIS-MUST-NEVER-BE-PRINTED-0123456789",
                "api-key",
                "sk-ant",
            ),
            ("sk_live_0123456789abcdefghij", "stripe-key", "sk_live"),
            (
                "ghp_0123456789abcdefghijklmnopqrstuvwx",
                "github-token",
                "ghp_",
            ),
            ("xoxb-1234567890-abcdef", "slack-token", "xoxb-"),
            (
                "AIzaSyA1234567890abcdefghijklmnopqrstuv",
                "google-api-key",
                "AIza",
            ),
            (
                "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abcdefghijklmnop",
                "jwt",
                "eyJhbGciOiJIUzI1NiJ9",
            ),
            (
                "token Zx9Qp2LmN8vR4tY7wK3sB6hJ1cF5dG0aQe end",
                "high-entropy-token",
                "Zx9Qp2LmN8vR4tY7wK3sB6hJ1cF5dG0aQe",
            ),
        ] {
            let findings = scan(text);
            assert!(
                findings.iter().any(|f| f.pattern == pattern),
                "{text}: {:?}",
                findings
            );
            for finding in &findings {
                let shown = format!("{finding:?}");
                assert!(
                    !shown.contains(needle),
                    "the finding must not carry the value: {shown}"
                );
            }
            assert!(findings
                .iter()
                .all(|f| f.id.starts_with("S-") && f.id.len() == 14));
        }
    }

    #[test]
    fn ordinary_text_is_not_flagged() {
        for text in [
            "echo retry-ok; echo done >&2",
            "d7f2c4626d8f0f8b1a2c3d4e5f6a7b8c9d0e1f2a",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "550e8400-e29b-41d4-a716-446655440000",
            "/Users/someone/work/project/src/lib.rs",
            "docs/requirements/H2-evidence-retention.md",
            "harness.task.bundle/v1",
            "T-demo-20261221-add-retry",
            "retry with jitter added; next: ship it",
            "assert slugify.slug('a  b') == 'a-b'",
            "1380000000 short",
            "19900307 not an id",
        ] {
            let findings = scan(text);
            assert!(findings.is_empty(), "{text}: {findings:?}");
        }
    }

    #[test]
    fn base64_is_decoded_before_reading_and_the_position_says_so() {
        // `13800000000` in base64.
        let findings = scan("echo MTM4MDAwMDAwMDA=");
        assert_eq!(patterns_of(&findings), ["cn-phone"], "{findings:?}");
        assert!(
            findings[0].place.ends_with(" line 1 (base64)"),
            "{}",
            findings[0].place
        );

        // The base64 of an ordinary sentence is read as that sentence, not as a random token.
        let sentence = crate::bundle::base64_encode(b"the quick brown fox jumps over the lazy dog");
        assert!(scan(&sentence).is_empty(), "{sentence}");
        // And base64 of a key is found through its prefix.
        let key = crate::bundle::base64_encode(b"sk-ant-0123456789abcdefghijklmnop");
        let findings = scan(&key);
        assert!(patterns_of(&findings).contains(&"api-key"), "{findings:?}");
        assert!(
            findings[0].place.ends_with(" line 1 (base64)"),
            "{findings:?}"
        );
    }

    #[test]
    fn a_json_value_is_read_by_field_path_and_lines_are_counted() {
        let value = serde_json::json!({
            "title": "call 13800000000",
            "dod": [{"check": "echo ok"}, {"check": "curl -H 'Authorization: Bearer Zx9Qp2LmN8vR4tY7wK3sB6hJ1cF5dG0aQe'"}],
        });
        let mut findings = Vec::new();
        scan_value("task", &value, &mut findings);
        assert_eq!(
            findings
                .iter()
                .map(|f| f.place.as_str())
                .collect::<Vec<_>>(),
            ["task.title line 1", "task.dod[1].check line 1"],
            "{findings:?}"
        );
        let mut findings = Vec::new();
        scan_text("handoff", "one\ntwo\nphone 13800000000\n", &mut findings);
        assert_eq!(findings[0].place, "handoff line 3");
    }

    #[test]
    fn a_caller_that_takes_them_out_is_told_where_they_are() {
        let token = "Zx9Qp2LmN8vR4tY7wK3sB6hJ1cF5dG0aQe";
        let text = format!("a sk-ant-0123456789abcdef, 13800000000 and {token} here");
        let found: Vec<&str> = spans(&text).into_iter().map(|span| &text[span]).collect();
        assert_eq!(found, ["sk-ant-0123456789abcdef", "13800000000", token]);
        // A number inside a key is part of the key, and nothing is named twice.
        let text = "key sk-13800000000-13800000000 end";
        assert_eq!(spans(text), [4..30]);
        assert!(spans("nothing 1380000000 here").is_empty());
    }

    #[test]
    fn the_same_finding_has_the_same_id_and_a_moved_one_does_not() {
        let first = scan("phone 13800000000");
        let again = scan("phone 13800000000");
        assert_eq!(first[0].id, again[0].id);
        let mut moved = Vec::new();
        scan_text("handoff", "phone 13800000000", &mut moved);
        assert_ne!(first[0].id, moved[0].id, "the place is part of the id");
    }
}
