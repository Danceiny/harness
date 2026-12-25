//! Comment Sicko: find comments that only restate the code, so they can become types or lint.
//!
//! Writing agents defend their own comments. This module is a scanner over a file, or over the comments one
//! task added. A comment is suspect when the statement below it already says every word of it. A reason, a
//! condition, a number or a unit is a word the code does not have, and keeps it: when unsure, keep. Neighbouring
//! comment lines are one comment. Documentation comments, strings and files without comments are not read.
use std::collections::BTreeSet;

use crate::util::Result;

/// One suspect comment, from `line` to `end`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub line: usize,
    pub end: usize,
    pub text: String,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Slash,
    Hash,
    Dash,
}

/// How comments are written in this file; None for a file that has none, or one not known here.
fn family(path: &str) -> Option<Family> {
    let name = path.rsplit('/').next().unwrap_or(path);
    if matches!(name, "Makefile" | "makefile" | "GNUmakefile" | "Dockerfile" | "Gemfile" | "Rakefile") {
        return Some(Family::Hash);
    }
    match name.rsplit_once('.')?.1.to_lowercase().as_str() {
        "rs" | "go" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "java" | "kt" | "kts" | "scala" | "swift" | "c" | "cc" | "cpp"
        | "h" | "hpp" | "cs" | "php" | "dart" | "m" | "mm" | "proto" | "gradle" => Some(Family::Slash),
        "py" | "rb" | "sh" | "bash" | "zsh" | "pl" | "ex" | "exs" | "yml" | "yaml" | "toml" | "tf" | "mk" => Some(Family::Hash),
        "sql" | "lua" | "hs" => Some(Family::Dash),
        _ => None,
    }
}

/// The lines, counted from 0, that begin inside a string or a here-document: what looks like a comment there is text.
fn inside_text(path: &str, family: Family, source: &str) -> BTreeSet<usize> {
    let ending = path.rsplit('.').next().unwrap_or("").to_lowercase();
    let shell = matches!(ending.as_str(), "sh" | "bash" | "zsh");
    // Quotes that may hold a line break, the longest first.
    let long: &[&str] = match (family, ending.as_str()) {
        (_, "py" | "toml") => &["\"\"\"", "'''"],
        (_, "java" | "kt" | "kts" | "scala" | "swift") => &["\"\"\""],
        (_, "rs") => &["\""],
        (_, "sh" | "bash" | "zsh" | "rb" | "php") => &["\"", "'"],
        (_, "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "go") => &["`"],
        (Family::Dash, _) => &["'"],
        _ => &[],
    };
    let raw = |text: &str| -> Option<String> {
        let hashes = text.strip_prefix('r')?.chars().take_while(|ch| *ch == '#').count();
        (hashes > 0 && text[1 + hashes..].starts_with('"')).then(|| format!("\"{}", "#".repeat(hashes)))
    };
    let mut out = BTreeSet::new();
    let mut open: Option<(String, bool)> = None;
    let mut block = false;
    let mut document: Option<String> = None;
    for (number, line) in source.lines().enumerate() {
        if let Some(end) = &document {
            out.insert(number);
            if line.trim() == end {
                document = None;
            }
            continue;
        }
        if open.is_some() {
            out.insert(number);
        }
        let mut at = 0;
        while at < line.len() {
            let rest = &line[at..];
            let step = rest.chars().next().map_or(1, char::len_utf8);
            if block {
                match rest.starts_with("*/") {
                    true => (block, at) = (false, at + 2),
                    false => at += step,
                }
                continue;
            }
            if let Some((quote, escapes)) = &open {
                if *escapes && rest.starts_with('\\') {
                    at += 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
                } else if rest.starts_with(quote.as_str()) {
                    at += quote.len();
                    open = None;
                } else {
                    at += step;
                }
                continue;
            }
            let bare = line[..at].chars().next_back().map_or(true, char::is_whitespace);
            match family {
                Family::Slash if rest.starts_with("//") => break,
                Family::Hash if rest.starts_with('#') && bare => break,
                Family::Dash if rest.starts_with("--") => break,
                Family::Slash if rest.starts_with("/*") => {
                    (block, at) = (true, at + 2);
                    continue;
                }
                _ => {}
            }
            if ending == "rs" {
                if let Some(end) = raw(rest) {
                    at += end.len() + 1;
                    open = Some((end, false));
                    continue;
                }
                // A lifetime is not a quote; a character is.
                if let Some(text) = rest.strip_prefix('\'') {
                    let width = if text.starts_with('\\') { text[1..].find('\'').map(|end| end + 1) } else { text.chars().next().map(char::len_utf8).filter(|width| text[*width..].starts_with('\'')) };
                    at += width.map_or(1, |width| width + 2);
                    continue;
                }
            }
            if (shell || ending == "rb") && rest.starts_with("<<") && !rest.starts_with("<<<") {
                let word = rest[2..].trim_start_matches(['-', '~']).trim_start().trim_start_matches(['\'', '"', '\\']);
                let word: String = word.chars().take_while(|ch| ch.is_alphanumeric() || *ch == '_').collect();
                if word.chars().next().is_some_and(char::is_alphabetic) {
                    document = Some(word);
                    break;
                }
            }
            if shell && rest.starts_with('\\') {
                at += 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
                continue;
            }
            if let Some(quote) = long.iter().find(|quote| rest.starts_with(**quote)) {
                open = Some((quote.to_string(), !(*quote == "'" && (shell || family == Family::Dash) || *quote == "`" && ending == "go")));
                at += quote.len();
                continue;
            }
            // A quote that ends on its line, or is an apostrophe.
            if rest.starts_with(['"', '\'']) {
                let quote = rest.as_bytes()[0];
                let bytes = rest.as_bytes();
                let mut end = 1;
                while end < bytes.len() && bytes[end] != quote {
                    end += if bytes[end] == b'\\' { 2 } else { 1 };
                }
                at += if end < bytes.len() { end + 1 } else { 1 };
                continue;
            }
            at += step;
        }
    }
    out
}

/// One comment that has its lines to itself.
struct Comment {
    line: usize,
    end: usize,
    text: String,
    whole_lines: bool,
}

/// The whole-line comments of a file, documentation left out. Neighbouring lines at one indentation are one.
fn read(path: &str, source: &str) -> Vec<Comment> {
    let Some(family) = family(path) else { return Vec::new() };
    let text = inside_text(path, family, source);
    let mark = match family {
        Family::Slash => "//",
        Family::Hash => "#",
        Family::Dash => "--",
    };
    let documents = |line: &str| match family {
        // `//export F`, `//go:build`, `//nolint`: written without a space, and read by a tool.
        Family::Slash => ["///", "//!"].iter().any(|start| line.starts_with(start)) || line[2..].starts_with(|ch: char| ch.is_ascii_lowercase()),
        Family::Hash => ["#!", "#:"].iter().any(|start| line.starts_with(start)),
        Family::Dash => line.starts_with("---"),
    };
    let lines: Vec<&str> = source.lines().collect();
    let mut out: Vec<Comment> = Vec::new();
    let mut indent = None;
    let mut at = 0;
    while at < lines.len() {
        let (line, first) = (lines[at].trim(), at);
        at += 1;
        if text.contains(&first) {
            indent = None;
            continue;
        }
        if family == Family::Slash && line.starts_with("/*") {
            indent = None;
            let mut body = line[2..].to_string();
            while !body.contains("*/") && at < lines.len() {
                body = format!("{body} {}", lines[at].trim().trim_start_matches('*').trim());
                at += 1;
            }
            let (body, after) = body.split_once("*/").unwrap_or((&body, ""));
            if !line.starts_with("/**") && after.trim().is_empty() {
                out.push(Comment { line: first + 1, end: at, text: body.trim().to_string(), whole_lines: false });
            }
            continue;
        }
        if !line.starts_with(mark) || documents(line) {
            indent = None;
            continue;
        }
        let deep = lines[first].len() - lines[first].trim_start().len();
        let body = line.trim_start_matches(mark).trim();
        match out.last_mut().filter(|_| indent == Some(deep)) {
            Some(comment) => {
                comment.text = format!("{} {body}", comment.text).trim().to_string();
                comment.end = first + 1;
            }
            None => out.push(Comment { line: first + 1, end: first + 1, text: body.to_string(), whole_lines: true }),
        }
        indent = Some(deep);
    }
    out
}

/// The words of a comment, or of the names in code, in the form two spellings of one word share.
fn words(text: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut before = ' ';
    for ch in text.chars() {
        if !ch.is_alphanumeric() || (ch.is_uppercase() && before.is_lowercase()) {
            parts.push(String::new());
        }
        if ch.is_alphanumeric() {
            parts.last_mut().expect("there is a part").extend(ch.to_lowercase());
        }
        before = ch;
    }
    parts.retain(|part| !part.is_empty());
    parts
        .into_iter()
        .map(|word| {
            for end in ["ing", "ies", "ed", "es", "s", "e", "y"] {
                if word.is_ascii() && word.len() >= end.len() + 3 && word.ends_with(end) {
                    return word[..word.len() - end.len()].to_string();
                }
            }
            word
        })
        .collect()
}

const ARTICLES: &str = "a an the this that these those of to for in into on at and with is are be we our it its here now by from as all each new next then value variable function method";

/// The verbs any statement can be told with. A comment without one is a heading over the lines that follow.
const VERBS: &str = "increment decrement return set get loop iterate initialize init declare import export call create make delete remove update add append insert \
    check define assign store save load read write fetch build compute calculate run use print show handle do perform start";

fn suspect_reason(text: &str, code: &str) -> Option<&'static str> {
    let bare = text.trim_end_matches([':', '.', '!']).to_lowercase();
    if ["todo", "fixme", "xxx"].contains(&bare.as_str()) {
        return Some("empty marker; turn into a task or delete");
    }
    let rule = ["--", "==", "**", "##", "~~", "──"].iter().any(|rule| text.contains(rule));
    let known = |list: &str| -> BTreeSet<String> { words(list).into_iter().collect() };
    let (articles, verbs) = (known(ARTICLES), known(VERBS));
    let said: Vec<String> = words(text).into_iter().filter(|word| !articles.contains(word)).collect();
    // "Creating a stream" stands over what follows; "Create a stream" tells the next line.
    let first = bare.split_whitespace().find(|word| !["now", "then", "next", "and"].contains(word)).unwrap_or("");
    let rest_of_it = bare.split_whitespace().nth(1).unwrap_or("");
    let noun = matches!(rest_of_it, "of" | "with") || words(first).len() != 1;
    let told = !noun && !first.ends_with("ing") && !bare.ends_with('?') && words(first).first().is_some_and(|word| verbs.contains(word));
    let (held, mut rest) = (known(code), said.iter().filter(|word| !verbs.contains(*word)).peekable());
    (!rule && told && rest.peek().is_some() && rest.all(|word| held.contains(word))).then_some("restates the next statement")
}

fn documents_go(text: &str, code: &str) -> bool {
    let first = text.split_whitespace().next().unwrap_or("");
    ["func ", "type ", "var ", "const ", "package "].iter().any(|word| code.starts_with(word)) || code.starts_with(&format!("{first}("))
}

/// Scan source text for restating comments. How comments look there is told from `path`.
pub fn scan(path: &str, source: &str) -> Result<Vec<Finding>> {
    let lines: Vec<&str> = source.lines().collect();
    Ok(read(path, source)
        .into_iter()
        .filter_map(|comment| {
            // In Go what stands over a declaration is its documentation.
            // The statement right below: a blank line between makes the comment a heading.
            let code = lines.get(comment.end).copied().unwrap_or("");
            if path.ends_with(".go") && documents_go(&comment.text, code.trim()) {
                return None;
            }
            let reason = suspect_reason(&comment.text, code)?;
            Some(Finding { line: comment.line, end: comment.end, text: comment.text, reason: format!("{reason} in {path}") })
        })
        .collect())
}

/// Of [`scan`], the comments with a line that was not in the file `before`. Old comments are nobody's current work.
pub fn scan_added(path: &str, before: Option<&str>, now: &str) -> Result<Vec<Finding>> {
    let had: BTreeSet<&str> = before.unwrap_or_default().lines().map(str::trim).collect();
    let lines: Vec<&str> = now.lines().collect();
    let mut found = scan(path, now)?;
    found.retain(|finding| lines[finding.line - 1..finding.end].iter().any(|line| !had.contains(line.trim())));
    Ok(found)
}

pub fn shown(path: &str, finding: &Finding) -> String {
    format!("{}:{}: {} ({})", path, finding.line, finding.text, finding.reason)
}

/// Fail when any finding exists — for an optional Definition-of-Done item.
pub fn problems(path: &str, source: &str) -> Result<Vec<String>> {
    Ok(scan(path, source)?.iter().map(|finding| shown(path, finding)).collect())
}

/// Remove suspect line comments, each one whole. Block comments and those behind code are left alone
/// (too easy to mangle). Returns (new source, lines removed).
pub fn apply_line_deletions(path: &str, source: &str) -> Result<(String, usize)> {
    let whole: BTreeSet<usize> = read(path, source).iter().filter(|comment| comment.whole_lines).map(|comment| comment.line).collect();
    let kill: BTreeSet<usize> =
        scan(path, source)?.into_iter().filter(|finding| whole.contains(&finding.line)).flat_map(|finding| finding.line..=finding.end).collect();
    if kill.is_empty() {
        return Ok((source.to_string(), 0));
    }
    let kept: String =
        source.split_inclusive('\n').enumerate().filter(|(index, _)| !kill.contains(&(index + 1))).map(|(_, line)| line).collect();
    Ok((kept, kill.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn suspects(path: &str, source: &str) -> Vec<String> {
        scan(path, source).unwrap().into_iter().map(|finding| finding.text).collect()
    }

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
    fn a_word_the_code_does_not_have_keeps_the_comment() {
        for (path, source) in [
            ("a.py", "# Set after 14:00 because the supplier resets at noon\nreset_at = time(14)\n"),
            ("a.py", "# Set the offset\n# the supplier counts from one\noffset = 1\n"),
            ("a.py", "# Create the order only once\norder = create_order()\n"),
            ("a.go", "// Update timeout, in seconds\ntimeout = 30\n"),
            ("a.ts", "// 更新订单\norder.update()\n"),
            ("a.py", "# Create users\n\nusers = []\n"),
            ("a.py", "# Users\nusers = []\n"),
            ("a.rs", "// Creating a stream\nfn create_stream() {}\n"),
            ("a.py", "# For use with users\nusers = []\n"),
            ("a.go", "//export Set\nfunc Set() {}\n"),
            ("a.go", "// Set sets the counter.\nfunc (c *Counter) Set(n int) {}\n"),
            ("a.go", "\t// Next returns the next token.\n\tNext() Token\n"),
            ("a.py", "# Set of users\nusers = set()\n"),
            ("a.py", "# Add users?\nusers.add(user)\n"),
            ("a.py", "# --- add users ---\nusers.add(user)\n"),
            ("a.rs", "/// Returns the order.\nfn order() {}\n"),
            ("a.js", "// eslint-disable-next-line no-console\nconsole.log(a)\n"),
        ] {
            assert_eq!(suspects(path, source), Vec::<String>::new(), "{source}");
        }
        assert_eq!(suspects("a.ts", "// Create the refund service\nconst refundService = new RefundService();\n").len(), 1);
        assert_eq!(suspects("a.sql", "-- Get the orders\nSELECT * FROM orders;\n").len(), 1);
        assert_eq!(suspects("a.py", "# TODO\nx = 1\n").len(), 1);
    }

    #[test]
    fn what_only_looks_like_a_comment_is_not_read() {
        for (path, source) in [
            ("README.md", "# Create a project\nCreate a project with init.\n"),
            ("a.py", "text = \"\"\"\n# Update orders\nupdate orders\n\"\"\"\n"),
            ("a.sh", "cat > x.sh <<'EOF'\n# Update orders\nupdate orders\nEOF\n"),
            ("a.sh", "awk '\n# Print orders\nprint orders\n'\n"),
            ("a.rs", "let a = r#\"\n// Set counter\ncounter = 1\n\"#;\n"),
            ("a.ts", "const a = `\n// Set counter\ncounter = 1\n`;\n"),
        ] {
            assert_eq!(suspects(path, source), Vec::<String>::new(), "{source}");
            assert_eq!(apply_line_deletions(path, source).unwrap(), (source.to_string(), 0));
        }
        // What stands before does not hide a comment: a character, a lifetime, an apostrophe, a quote in a comment.
        for (path, before) in [
            ("a.rs", "fn a<'a>(b: &'a str) { b.find('\"'); c('\\''); }"),
            ("a.rs", "// it's a \"quote"),
            ("a.py", "a = \"it's\"  # don't"),
            ("a.sh", "echo \\\" \"$#\" ${a#b}"),
            ("a.yml", "text: it's here"),
            ("a.sh", "cat <<EOF\ntext \"\nEOF"),
        ] {
            let mark = if path == "a.rs" { "//" } else { "#" };
            let source = format!("{before}\n\n{mark} Set counter\ncounter = 1\n");
            assert_eq!(suspects(path, &source), ["Set counter"], "{source}");
        }
    }

    #[test]
    fn only_what_this_change_added_is_looked_at() {
        let old = "# Set counter\ncounter = 1\n";
        let now = format!("{old}# Set offset\noffset = 1\n");
        let texts = |before| scan_added("a.py", before, &now).unwrap().into_iter().map(|finding| finding.text).collect::<Vec<_>>();
        assert_eq!(texts(Some(old)), ["Set offset"]);
        assert_eq!(texts(None).len(), 2, "a new file is all of it new");
    }

    #[test]
    fn apply_deletes_whole_line_restatements_only() {
        let source = "// Increment the counter\ncounter += 1;\n// Why: supplier counts from one\noffset = 1;\n";
        let (next, removed) = apply_line_deletions("demo.rs", source).unwrap();
        assert_eq!(removed, 1);
        assert!(!next.contains("Increment"));
        assert!(next.contains("Why: supplier"));
        assert!(next.contains("counter += 1"));
        // A comment of two lines goes whole or stays whole; line endings stay as they were.
        let two = "a = 1\r\n# Create the refund\r\n# service\r\nrefund_service = 1\r\n";
        assert_eq!(apply_line_deletions("a.py", two).unwrap(), ("a = 1\r\nrefund_service = 1\r\n".to_string(), 2));
        let kept = "# Set the offset\n# because the supplier counts from one\noffset = 1\n";
        assert_eq!(apply_line_deletions("a.py", kept).unwrap().1, 0);
    }
}
