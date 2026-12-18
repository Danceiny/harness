//! Comment Sicko: find comments that only restate the code, so they can become types or lint.
//!
//! Writing agents defend their own comments. This module is a read-only scanner over a text range
//! (typically a diff hunk or a file). It never deletes anything; applying a deletion is a separate
//! reviewer-tier or human step. Decision comments ("why") are kept; "what" comments are suspect.
use crate::util::Result;

/// One suspect comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub line: usize,
    pub text: String,
    pub reason: String,
}

/// Scan source text for restating comments. `path` is only used in reasons.
pub fn scan(path: &str, source: &str) -> Result<Vec<Finding>> {
    let mut findings = Vec::new();
    let mut block: Option<(usize, String)> = None;
    for (index, line) in source.lines().enumerate() {
        let number = index + 1;
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("/*") {
            let mut body = rest.to_string();
            if let Some(end) = body.find("*/") {
                body.truncate(end);
                push_if_suspect(&mut findings, path, number, &body);
                block = None;
            } else {
                block = Some((number, body));
            }
            continue;
        }
        if let Some((start, mut body)) = block.take() {
            if let Some(end) = trimmed.find("*/") {
                if end > 0 {
                    body.push(' ');
                    body.push_str(trimmed[..end].trim());
                }
                push_if_suspect(&mut findings, path, start, &body);
            } else {
                body.push(' ');
                body.push_str(trimmed);
                block = Some((start, body));
            }
            continue;
        }
        if let Some(rest) = line_comment_body(trimmed) {
            push_if_suspect(&mut findings, path, number, rest);
        }
    }
    Ok(findings)
}

/// Fail when any finding exists — for an optional Definition-of-Done item.
pub fn problems(path: &str, source: &str) -> Result<Vec<String>> {
    Ok(scan(path, source)?
        .into_iter()
        .map(|finding| {
            format!(
                "{}:{}: {} ({})",
                path, finding.line, finding.text, finding.reason
            )
        })
        .collect())
}

/// Remove whole-line suspect comments. Block comments and mid-line `//` are left alone
/// (too easy to mangle). Returns (new source, lines removed).
pub fn apply_line_deletions(path: &str, source: &str) -> Result<(String, usize)> {
    let findings = scan(path, source)?;
    let kill: std::collections::BTreeSet<usize> = findings
        .into_iter()
        .filter(|finding| {
            source
                .lines()
                .nth(finding.line.saturating_sub(1))
                .is_some_and(|line| {
                    let trimmed = line.trim_start();
                    trimmed.starts_with("//")
                        || trimmed.starts_with('#')
                        || trimmed.starts_with("--")
                })
        })
        .map(|finding| finding.line)
        .collect();
    if kill.is_empty() {
        return Ok((source.to_string(), 0));
    }
    let mut out = Vec::new();
    let mut removed = 0;
    for (index, line) in source.lines().enumerate() {
        if kill.contains(&(index + 1)) {
            removed += 1;
            continue;
        }
        out.push(line);
    }
    let mut text = out.join("\n");
    if source.ends_with('\n') {
        text.push('\n');
    }
    Ok((text, removed))
}

fn line_comment_body(trimmed: &str) -> Option<&str> {
    for marker in ["//", "#", "--"] {
        if let Some(rest) = trimmed.strip_prefix(marker) {
            return Some(rest.trim());
        }
    }
    None
}

fn push_if_suspect(out: &mut Vec<Finding>, path: &str, line: usize, body: &str) {
    let text = body.trim();
    if text.is_empty() {
        return;
    }
    if keep_decision(text) {
        return;
    }
    if let Some(reason) = suspect_reason(text) {
        out.push(Finding {
            line,
            text: text.to_string(),
            reason: format!("{reason} in {path}"),
        });
    }
}

fn keep_decision(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.starts_with("why")
        || lower.starts_with("because")
        || lower.starts_with("note:")
        || lower.starts_with("safety:")
        || lower.starts_with("invariant:")
        || lower.contains("must not")
        || lower.contains("do not")
        || lower.contains("don't")
        || lower.contains("hack:")
        || lower.contains("workaround")
        || lower.contains("see #")
        || lower.contains("http://")
        || lower.contains("https://")
}

fn suspect_reason(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    // Classic restatements.
    if lower.starts_with("increment")
        || lower.starts_with("decrement")
        || lower.starts_with("return ")
        || lower.starts_with("set ")
        || lower.starts_with("get ")
        || lower.starts_with("loop ")
        || lower.starts_with("iterate")
        || lower.starts_with("initialize")
        || lower.starts_with("declare")
        || lower.starts_with("import ")
        || lower.starts_with("export ")
        || lower.starts_with("call ")
        || lower.starts_with("create ")
        || lower.starts_with("delete ")
        || lower.starts_with("update ")
    {
        return Some("restates the next statement");
    }
    if lower == "todo" || lower == "fixme" || lower == "xxx" {
        return Some("empty marker; turn into a task or delete");
    }
    // Very short noun phrases that add no why.
    let words = lower.split_whitespace().count();
    if words <= 3
        && !lower.contains('?')
        && ["counter", "index", "temp", "temporary", "helper", "util", "utils", "wrapper"]
            .iter()
            .any(|word| lower.contains(word))
    {
        return Some("label that should be a name, not a comment");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_restating_line_comments_and_keeps_why() {
        let source = r#"
// Increment the counter
counter += 1;
// Why: the supplier counts from one on the wire
offset = 1;
/* Get the user */
user = load();
"#;
        let findings = scan("demo.rs", source).unwrap();
        assert_eq!(findings.len(), 2, "{findings:?}");
        assert!(findings[0].text.to_lowercase().contains("increment"));
        assert!(findings[1].text.to_lowercase().contains("get the user"));
        assert!(problems("demo.rs", source).unwrap().len() == 2);
    }

    #[test]
    fn ignores_decision_and_link_comments() {
        let source = r#"
# Safety: must not run under the agent's shell
# see https://example.com/adr-12
-- invariant: at most one active lease
"#;
        assert!(scan("x.sh", source).unwrap().is_empty());
    }

    #[test]
    fn apply_deletes_whole_line_restatements_only() {
        let source = "// Increment the counter\ncounter += 1;\n// Why: supplier counts from one\noffset = 1;\n";
        let (next, removed) = apply_line_deletions("demo.rs", source).unwrap();
        assert_eq!(removed, 1);
        assert!(!next.contains("Increment"));
        assert!(next.contains("Why: supplier"));
        assert!(next.contains("counter += 1"));
    }
}
