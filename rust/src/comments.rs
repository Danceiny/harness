//! Comment Sicko: find comments that only restate the code, so they can become types or lint.
//!
//! Writing agents defend their own comments. This module is a scanner over a file, or over the comments one
//! task added. A comment is suspect when the statement below it already says every word of it. A reason, a
//! condition, a number or a unit is a word the code does not have, and keeps it: when unsure, keep. Neighbouring
//! comment lines are one comment. Documentation comments, strings and files without comments are not read.
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bail;
use crate::paths::Project;
use crate::tasks::Task;
use crate::util::{self, HarnessError, Result};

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
    if matches!(
        name,
        "Makefile" | "makefile" | "GNUmakefile" | "Dockerfile" | "Gemfile" | "Rakefile"
    ) {
        return Some(Family::Hash);
    }
    match name.rsplit_once('.')?.1.to_lowercase().as_str() {
        "rs" | "go" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "java"
        | "kt" | "kts" | "scala" | "swift" | "c" | "cc" | "cpp" | "h" | "hpp" | "cs" | "php"
        | "dart" | "m" | "mm" | "proto" | "gradle" => Some(Family::Slash),
        "py" | "rb" | "sh" | "bash" | "zsh" | "pl" | "ex" | "exs" | "yml" | "yaml" | "toml"
        | "tf" | "mk" => Some(Family::Hash),
        "sql" | "lua" | "hs" => Some(Family::Dash),
        _ => None,
    }
}

/// Whether a YAML line opens a block scalar (`key: |`, `key: >-`, `- |2`): the lines below it are text.
fn yaml_scalar_opener(line: &str) -> bool {
    let code = match line.find(" #") {
        Some(at) => &line[..at],
        None => line,
    }
    .trim_end();
    let token = code
        .rsplit(|ch: char| ch.is_whitespace())
        .next()
        .unwrap_or("");
    let mut chars = token.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if first != '|' && first != '>' {
        return false;
    }
    if !chars.all(|ch| ch == '+' || ch == '-' || ch.is_ascii_digit()) {
        return false;
    }
    code.contains(':') || code.trim_start().starts_with("- ")
}

/// Whether the text before a quote on a YAML line is where a scalar value starts (`key: "…`, `- "…`).
fn yaml_scalar_start(before: &str) -> bool {
    let trimmed = before.trim_end();
    trimmed.is_empty() || trimmed == "-" || trimmed.ends_with(':')
}

/// The lines, counted from 0, that begin inside a string, a here-document, a block scalar or a
/// `=begin` comment: what looks like a comment there is text.
fn inside_text(path: &str, family: Family, source: &str) -> BTreeSet<usize> {
    let ending = path.rsplit('.').next().unwrap_or("").to_lowercase();
    let shell = matches!(ending.as_str(), "sh" | "bash" | "zsh");
    let yaml = matches!(ending.as_str(), "yml" | "yaml");
    // Quotes that may hold a line break, the longest first.
    let long: &[&str] = match (family, ending.as_str()) {
        (_, "py" | "toml") => &["\"\"\"", "'''"],
        (_, "java" | "kt" | "kts" | "scala" | "swift" | "cs") => &["\"\"\""],
        (_, "rs") => &["\""],
        (_, "sh" | "bash" | "zsh" | "rb" | "php") => &["\"", "'"],
        (_, "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "go") => &["`"],
        (Family::Dash, _) => &["'"],
        _ => &[],
    };
    let raw = |text: &str| -> Option<String> {
        let hashes = text
            .strip_prefix('r')?
            .chars()
            .take_while(|ch| *ch == '#')
            .count();
        (hashes > 0 && text[1 + hashes..].starts_with('"'))
            .then(|| format!("\"{}", "#".repeat(hashes)))
    };
    let mut out = BTreeSet::new();
    let mut open: Option<(String, bool)> = None;
    let mut block = false;
    let mut document: Option<String> = None;
    let mut yaml_block: Option<usize> = None;
    let mut ruby_block = false;
    for (number, line) in source.lines().enumerate() {
        if ruby_block {
            out.insert(number);
            if line.trim() == "=end" {
                ruby_block = false;
            }
            continue;
        }
        if ending == "rb" && line.starts_with("=begin") {
            ruby_block = true;
            out.insert(number);
            continue;
        }
        if let Some(base) = yaml_block {
            if line.trim().is_empty() || line.len() - line.trim_start().len() > base {
                out.insert(number);
                continue;
            }
            yaml_block = None;
        }
        if let Some(end) = &document {
            out.insert(number);
            let closed =
                line.trim() == end || (ending == "php" && line.trim().trim_end_matches(';') == end);
            if closed {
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
            let bare = line[..at]
                .chars()
                .next_back()
                .map_or(true, char::is_whitespace);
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
                    let width = if text.starts_with('\\') {
                        text[1..].find('\'').map(|end| end + 1)
                    } else {
                        text.chars()
                            .next()
                            .map(char::len_utf8)
                            .filter(|width| text[*width..].starts_with('\''))
                    };
                    at += width.map_or(1, |width| width + 2);
                    continue;
                }
            }
            if ending == "cs" && rest.starts_with("@\"") {
                open = Some(("\"".to_string(), false));
                at += 2;
                continue;
            }
            if ending == "lua" && rest.starts_with("[[") {
                open = Some(("]]".to_string(), false));
                at += 2;
                continue;
            }
            if ending == "php" && rest.starts_with("<<<") {
                let word: String = rest[3..]
                    .trim_start()
                    .trim_start_matches(['\'', '"'])
                    .chars()
                    .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
                    .collect();
                if word.chars().next().is_some_and(char::is_alphabetic) {
                    document = Some(word);
                    break;
                }
            }
            if (shell || ending == "rb") && rest.starts_with("<<") && !rest.starts_with("<<<") {
                let word = rest[2..]
                    .trim_start_matches(['-', '~'])
                    .trim_start()
                    .trim_start_matches(['\'', '"', '\\']);
                let word: String = word
                    .chars()
                    .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
                    .collect();
                if word.chars().next().is_some_and(char::is_alphabetic) {
                    document = Some(word);
                    break;
                }
            }
            if shell && rest.starts_with('\\') {
                at += 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
                continue;
            }
            if yaml
                && (rest.starts_with('"') || rest.starts_with('\''))
                && yaml_scalar_start(&line[..at])
            {
                let quote = rest.as_bytes()[0];
                let bytes = rest.as_bytes();
                let mut end = 1;
                while end < bytes.len()
                    && (bytes[end] != quote || (quote == b'"' && bytes[end - 1] == b'\\'))
                {
                    end += 1;
                }
                if end < bytes.len() {
                    at += end + 1;
                } else {
                    open = Some(((quote as char).to_string(), false));
                    at = line.len();
                }
                continue;
            }
            if let Some(quote) = long.iter().find(|quote| rest.starts_with(**quote)) {
                open = Some((
                    quote.to_string(),
                    !(*quote == "'" && (shell || family == Family::Dash)
                        || *quote == "`" && ending == "go"),
                ));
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
                if end < bytes.len() {
                    at += end + 1;
                } else if ending == "py" && rest.ends_with('\\') {
                    // A backslash before the newline carries the string onto the next line.
                    open = Some(((quote as char).to_string(), true));
                    at = line.len();
                } else {
                    at += 1;
                }
                continue;
            }
            at += step;
        }
        if open.is_none() && !block && document.is_none() && yaml && yaml_scalar_opener(line) {
            yaml_block = Some(line.len() - line.trim_start().len());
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

/// The whole-line comments of a file, documentation left out. Neighbouring comment lines at one
/// indentation are one comment; so are lines of one block comment. A comment with a line that gives
/// a reason, or that carries on from the line above, stays one comment and is judged as a whole.
fn read(path: &str, source: &str) -> Vec<Comment> {
    let Some(family) = family(path) else {
        return Vec::new();
    };
    let text = inside_text(path, family, source);
    let mark = match family {
        Family::Slash => "//",
        Family::Hash => "#",
        Family::Dash => "--",
    };
    let documents = |line: &str| match family {
        // `//export F`, `//go:build`, `//nolint`: written without a space, and read by a tool.
        Family::Slash => {
            ["///", "//!"].iter().any(|start| line.starts_with(start))
                || line[2..].starts_with(|ch: char| ch.is_ascii_lowercase())
        }
        Family::Hash => ["#!", "#:"].iter().any(|start| line.starts_with(start)),
        Family::Dash => line.starts_with("---"),
    };
    let lines: Vec<&str> = source.lines().collect();
    let mut out: Vec<Comment> = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let (line, first) = (lines[at].trim(), at);
        at += 1;
        if text.contains(&first) {
            continue;
        }
        if family == Family::Slash && line.starts_with("/*") {
            let mut body = line[2..].to_string();
            while !body.contains("*/") && at < lines.len() {
                body = format!("{body} {}", lines[at].trim().trim_start_matches('*').trim());
                at += 1;
            }
            let (body, after) = body.split_once("*/").unwrap_or((&body, ""));
            if !line.starts_with("/**") && after.trim().is_empty() {
                out.push(Comment {
                    line: first + 1,
                    end: at,
                    text: body.trim().to_string(),
                    whole_lines: false,
                });
            }
            continue;
        }
        if !line.starts_with(mark) || documents(line) {
            continue;
        }
        let body = line.trim_start_matches(mark).trim();
        // A blank comment line (`#`, `//`) between two lines joins them: a reason on the far side of
        // the gap belongs to the same comment.
        if body.is_empty()
            && out
                .last()
                .is_some_and(|comment| comment.whole_lines && comment.end == first)
        {
            if let Some(comment) = out.last_mut() {
                comment.end = first + 1;
            }
            continue;
        }
        // Neighbouring whole-line comments are one comment, whatever their indentation: a reason on
        // a continuation line belongs to the line it explains. A block comment is its own unit.
        match out
            .last_mut()
            .filter(|comment| comment.whole_lines && comment.end == first)
        {
            Some(comment) => {
                comment.text = format!("{} {body}", comment.text).trim().to_string();
                comment.end = first + 1;
            }
            None => out.push(Comment {
                line: first + 1,
                end: first + 1,
                text: body.to_string(),
                whole_lines: true,
            }),
        }
    }
    out
}

/// Whether a comment states a reason or a condition: a clause introduced by a reason word, a rule,
/// a link or an issue. A reason anywhere in the comment keeps every line of it.
fn gives_reason(text: &str) -> bool {
    let lower = text.to_lowercase();
    let trimmed = lower.trim_start();
    let clauses = [
        "why",
        "because",
        "since ",
        "so that",
        "so the",
        "otherwise",
        "unless ",
        "until ",
        "must not",
        "do not",
        "don't",
        "never ",
        "note:",
        "safety:",
        "invariant:",
        "hack:",
        "workaround",
        "see #",
        "see http",
        "http://",
        "https://",
        "reason:",
        "caveat",
        "warning:",
        "todo:",
        "fixme:",
    ];
    if clauses
        .iter()
        .any(|word| trimmed.starts_with(word) || lower.contains(&format!(" {word}")))
    {
        return true;
    }
    text.contains("--") || text.contains("==") || text.contains("->") || text.contains('…')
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
            parts
                .last_mut()
                .expect("there is a part")
                .extend(ch.to_lowercase());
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

/// The words that point at a thing the statement below holds: a comment that names one is telling
/// that statement what to do, not labelling the lines under it.
const DETERMINERS: [&str; 14] = [
    "the", "a", "an", "this", "that", "these", "those", "its", "their", "our", "all", "each",
    "every", "both",
];

/// The names of a statement, each as the set of its parts: `approval_refusal` is one name of two
/// parts, `counter` one name of one. A comment names a thing of the statement when it says every
/// part of one of these; saying "refusals" alone names half of `approval_refusal` and so names nothing.
fn names(code: &str) -> Vec<BTreeSet<String>> {
    code.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|token| !token.is_empty())
        .map(|token| words(token).into_iter().collect())
        .filter(|parts: &BTreeSet<String>| !parts.is_empty())
        .collect()
}

/// The verbs any statement can be told with. A comment without one is a heading over the lines that follow.
const VERBS: &str = "increment decrement return set get loop iterate initialize init declare import export call create make delete remove update add append insert \
    check define assign store save load read write fetch build compute calculate run use print show handle do perform start break continue raise throw yield \
    drop skip push pop reverse sort filter map reduce join split parse encode decode serialize deserialize escape unescape format validate verify reset clear \
    close open begin end stop start restart wait sleep emit send receive register unregister subscribe publish notify log warn error fail pass allow deny \
    convert transform normalize compare match search find replace swap merge copy move rename link unlink touch flush commit rollback grant revoke";

/// The statement below with its string literals taken out. What a string holds is data the statement
/// carries, not what the statement says: `self.key(repo, ("--build-flag", "NODE_ENV=production"))`
/// builds nothing, so "build flags" over it is a heading and not a restatement of it.
fn outside_strings(code: &str) -> String {
    let mut out = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in code.chars() {
        match quote {
            Some(open) => {
                if escaped {
                    escaped = false;
                } else if ch == '\\' && open != '\'' {
                    escaped = true;
                } else if ch == open {
                    quote = None;
                }
                out.push(' ');
            }
            None => match ch {
                '"' | '`' => {
                    quote = Some(ch);
                    out.push(' ');
                }
                _ => out.push(ch),
            },
        }
    }
    out
}

/// The statement below a comment, as far as it continues: following lines while a bracket is open
/// or the line above ends in a continuation mark; a blank line or another comment ends it.
fn statement_below(lines: &[&str], start: usize, mark: &str, cap: usize, yaml: bool) -> String {
    let Some(first) = lines.get(start) else {
        return String::new();
    };
    let mut out = vec![*first];
    let mut depth = 0i32;
    let mut continues = ends_open(first, yaml);
    let mut index = start + 1;
    while index < lines.len() && out.len() < cap {
        let line = lines[index];
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(mark) || trimmed.starts_with("/*") {
            break;
        }
        if depth <= 0 && !continues {
            break;
        }
        depth += brackets(trimmed);
        continues = ends_open(trimmed, yaml);
        out.push(line);
        index += 1;
    }
    out.join("\n")
}

fn ends_open(line: &str, yaml: bool) -> bool {
    let trimmed = line.trim_end();
    trimmed.ends_with(['\\', ',', '+', '(', '[', '{'])
        || (yaml && trimmed.ends_with(':') && !trimmed.ends_with("::"))
}

/// The change in bracket depth across one line, ignoring brackets inside strings and comments.
fn brackets(line: &str) -> i32 {
    let mut depth = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in line.chars() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' && open != '\'' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    depth
}

/// What the rules make of one comment: the named rule it breaks, or the named gate that keeps it.
/// The gate is what `harness comments score --misses` reports, so a missed restatement says which
/// rule would have to change for it to be found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Judgement {
    /// A finding: the rule it breaks.
    Suspect(&'static str),
    /// Kept, and the gate that kept it.
    Kept(String),
}

impl Judgement {
    pub fn gate(&self) -> String {
        match self {
            Judgement::Suspect(rule) => (*rule).to_string(),
            Judgement::Kept(gate) => gate.clone(),
        }
    }
}

/// Judge one comment against the statement below it, and say which rule decided. Each gate below is
/// one criterion with a boundary a test can name; the order is the order a reader would read them in.
fn judge(text: &str, code: &str) -> Judgement {
    let kept = |gate: &str| Judgement::Kept(gate.to_string());
    // A comment is judged as a whole: a reason anywhere in it keeps every line of it.
    if gives_reason(text) {
        return kept("gives a reason, a rule or a link");
    }
    let bare = text.trim_end_matches([':', '.', '!']).to_lowercase();
    if ["todo", "fixme", "xxx"].contains(&bare.as_str()) {
        return Judgement::Suspect("empty marker; turn into a task or delete");
    }
    if ["--", "==", "**", "##", "~~", "──"]
        .iter()
        .any(|rule| text.contains(rule))
    {
        return kept("a drawn rule, not a sentence");
    }
    if bare.ends_with('?') {
        return kept("a question, not a telling");
    }
    let known = |list: &str| -> BTreeSet<String> { words(list).into_iter().collect() };
    let (articles, verbs) = (known(ARTICLES), known(VERBS));
    let said: Vec<String> = words(text)
        .into_iter()
        .filter(|word| !articles.contains(word))
        .collect();
    // "Creating a stream" stands over what follows; "Create a stream" tells the next line.
    let spoken: Vec<&str> = bare.split_whitespace().collect();
    let first = spoken
        .iter()
        .find(|word| !["now", "then", "next", "and"].contains(word))
        .copied()
        .unwrap_or("");
    if matches!(spoken.get(1).copied().unwrap_or(""), "of" | "with") || words(first).len() != 1 {
        return kept("a noun phrase, a heading over what follows");
    }
    if first.ends_with("ing") {
        return kept("a gerund, a heading over what follows");
    }
    if !words(first)
        .first()
        .is_some_and(|word| verbs.contains(word))
    {
        return kept("opens with no verb any statement can be told with");
    }
    // The statement's strings are data it carries, not what it says.
    let held = known(&outside_strings(code));
    let rest: Vec<&String> = said.iter().filter(|word| !verbs.contains(*word)).collect();
    if rest.is_empty() {
        return kept("says nothing the statement below could hold");
    }
    let spelt = |stem: &String| -> String { spelling(text, stem) };
    if let Some(missing) = rest.iter().find(|word| !held.contains(**word)) {
        return Judgement::Kept(format!(
            "the statement below does not say {:?}",
            spelt(missing)
        ));
    }
    // Without a determiner the comment points at no thing in particular, so a word it shares with the
    // statement has to be one of the statement's own names and not a piece of a longer one: `counter`
    // in `counter = 1` is the thing set, but "refusals" is only half of `approval_refusal`.
    if !spoken.iter().any(|word| DETERMINERS.contains(word)) {
        let heard: BTreeSet<&String> = said.iter().collect();
        if !names(&outside_strings(code))
            .iter()
            .any(|parts| parts.iter().all(|part| heard.contains(part)))
        {
            return Judgement::Kept(format!(
                "names no thing of the statement below, only part of one ({}), so it labels the lines under it",
                rest.iter().map(|word| spelt(word)).collect::<Vec<_>>().join(", ")
            ));
        }
    }
    Judgement::Suspect("restates the statement below")
}

/// How a comment spells the word a stem came from, for a message a reader can match to the text.
fn spelling(text: &str, stem: &str) -> String {
    let mut spoken = vec![String::new()];
    let mut before = ' ';
    for ch in text.chars() {
        if !ch.is_alphanumeric() || (ch.is_uppercase() && before.is_lowercase()) {
            spoken.push(String::new());
        }
        if ch.is_alphanumeric() {
            spoken.last_mut().expect("a part").push(ch);
        }
        before = ch;
    }
    spoken
        .into_iter()
        .find(|word| !word.is_empty() && words(word).first().is_some_and(|found| found == stem))
        .unwrap_or_else(|| stem.to_string())
}

/// Whether the statement below holds every word the comment says that is not an article or a verb —
/// the word-overlap gate, asked on its own. `judge` stops at the first gate, so a comment the verb
/// gate turns back never reaches this one; `--misses` asks it anyway, because "would more verbs find
/// this?" is answered by whether the overlap gate would have passed it.
pub fn overlap_misses(text: &str, code: &str) -> Option<String> {
    let known = |list: &str| -> BTreeSet<String> { words(list).into_iter().collect() };
    let (articles, verbs) = (known(ARTICLES), known(VERBS));
    let held = known(&outside_strings(code));
    let spoken = words(text);
    // The opening word counts as a verb the list already knows, because adding it is exactly what
    // widening the list would do: the question is whether the rest of the comment is in the code.
    let opener = spoken.first().cloned().unwrap_or_default();
    let said: Vec<String> = spoken
        .into_iter()
        .enumerate()
        .filter(|(at, word)| {
            !(*at == 0 && *word == opener) && !articles.contains(word) && !verbs.contains(word)
        })
        .map(|(_, word)| word)
        .collect();
    match said.iter().find(|word| !held.contains(*word)) {
        Some(missing) => Some(spelling(text, missing)),
        None if said.is_empty() => Some(String::new()),
        None => None,
    }
}

fn documents_go(text: &str, code: &str) -> bool {
    let first = text.split_whitespace().next().unwrap_or("");
    ["func ", "type ", "var ", "const ", "package "]
        .iter()
        .any(|word| code.starts_with(word))
        || code.starts_with(&format!("{first}("))
}

/// Every comment of a file with the rule that decided it. `scan` is the suspects of this; `--misses`
/// reports the gate that kept each comment a reader called a restatement.
pub fn judgements(path: &str, source: &str) -> Vec<(Finding, Judgement)> {
    let Some(family) = family(path) else {
        return Vec::new();
    };
    let mark = match family {
        Family::Slash => "//",
        Family::Hash => "#",
        Family::Dash => "--",
    };
    let yaml = matches!(
        path.rsplit('.')
            .next()
            .unwrap_or("")
            .to_lowercase()
            .as_str(),
        "yml" | "yaml"
    );
    let lines: Vec<&str> = source.lines().collect();
    read(path, source)
        .into_iter()
        .map(|comment| {
            // The statement right below: a blank line between makes the comment a heading.
            let code = statement_below(&lines, comment.end, mark, 12, yaml);
            // In Go what stands over a declaration is its documentation.
            let judgement = match path.ends_with(".go") && documents_go(&comment.text, code.trim())
            {
                true => Judgement::Kept("the documentation of a Go declaration".to_string()),
                false => judge(&comment.text, &code),
            };
            let reason = match &judgement {
                Judgement::Suspect(rule) => format!("{rule} in {path}"),
                Judgement::Kept(gate) => gate.clone(),
            };
            (
                Finding {
                    line: comment.line,
                    end: comment.end,
                    text: comment.text,
                    reason,
                },
                judgement,
            )
        })
        .collect()
}

/// Scan source text for restating comments. How comments look there is told from `path`.
pub fn scan(path: &str, source: &str) -> Result<Vec<Finding>> {
    Ok(judgements(path, source)
        .into_iter()
        .filter(|(_, judgement)| matches!(judgement, Judgement::Suspect(_)))
        .map(|(finding, _)| finding)
        .collect())
}

/// Of [`scan`], the comments with a line that was not in the file `before`. Old comments are nobody's current work.
pub fn scan_added(path: &str, before: Option<&str>, now: &str) -> Result<Vec<Finding>> {
    let had: BTreeSet<&str> = before.unwrap_or_default().lines().map(str::trim).collect();
    let lines: Vec<&str> = now.lines().collect();
    let mut found = scan(path, now)?;
    found.retain(|finding| {
        lines[finding.line - 1..finding.end]
            .iter()
            .any(|line| !had.contains(line.trim()))
    });
    Ok(found)
}

/// The findings of `scan` with the ones a reviewer already settled left out: a comment recorded as
/// `kept` (with a reason) or `replaced` (with a proven check) is not reported again. The text's digest
/// is the key, so the comment keeps its answer when the lines around it move. A check that reports a
/// false alarm every run is a check somebody turns off, and a kept comment costs a reason and a name
/// in the ledger, which a magic word in the source does not.
pub fn unsettled(project: Option<&Project>, path: &str, found: Vec<Finding>) -> Vec<Finding> {
    let settled: BTreeSet<String> = records(project)
        .into_iter()
        .filter(|record| {
            record.file == path && matches!(record.outcome.as_str(), "kept" | "replaced")
        })
        .map(|record| record.digest)
        .collect();
    if settled.is_empty() {
        return found;
    }
    found
        .into_iter()
        .filter(|finding| !settled.contains(&digest_of(&finding.text)))
        .collect()
}

pub fn shown(path: &str, finding: &Finding) -> String {
    format!(
        "{}:{}: {} ({})",
        path, finding.line, finding.text, finding.reason
    )
}

/// Fail when any finding exists — for an optional Definition-of-Done item.
pub fn problems(path: &str, source: &str) -> Result<Vec<String>> {
    Ok(scan(path, source)?
        .iter()
        .map(|finding| shown(path, finding))
        .collect())
}

/// Remove suspect line comments, each one whole. Block comments and those behind code are left alone
/// (too easy to mangle). Returns (new source, lines removed).
pub fn apply_line_deletions(path: &str, source: &str) -> Result<(String, usize)> {
    let whole: BTreeSet<usize> = read(path, source)
        .iter()
        .filter(|comment| comment.whole_lines)
        .map(|comment| comment.line)
        .collect();
    let kill: BTreeSet<usize> = scan(path, source)?
        .into_iter()
        .filter(|finding| whole.contains(&finding.line))
        .flat_map(|finding| finding.line..=finding.end)
        .collect();
    if kill.is_empty() {
        return Ok((source.to_string(), 0));
    }
    let kept: String = source
        .split_inclusive('\n')
        .enumerate()
        .filter(|(index, _)| !kill.contains(&(index + 1)))
        .map(|(_, line)| line)
        .collect();
    Ok((kept, kill.len()))
}

// --- review-gated apply, the result ledger, and replacing a comment with a lint ---------------------

/// The proof that a replacement check tells the bad sample from the good one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckProof {
    pub command: String,
    pub bad: String,
    pub good: String,
    pub bad_exit: i32,
    pub good_exit: i32,
}

/// One recorded outcome for one comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub at: String,
    pub file: String,
    pub line: usize,
    pub end: usize,
    pub text: String,
    pub digest: String,
    pub outcome: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub task: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<CheckProof>,
}

/// The ledger of outcomes: one JSON line per result, under the engineer home (never committed).
pub fn ledger_path(project: Option<&Project>) -> PathBuf {
    match project {
        Some(project) => crate::paths::project_state_dir(&project.id()).join("comments.jsonl"),
        None => crate::paths::home().join("comments.jsonl"),
    }
}

/// Every recorded outcome, oldest first.
pub fn records(project: Option<&Project>) -> Vec<Record> {
    util::read_jsonl(&ledger_path(project))
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect()
}

fn digest_of(text: &str) -> String {
    util::digest(text.trim(), 12)
}

fn append_record(project: Option<&Project>, record: &Record) -> Result<()> {
    let value =
        serde_json::to_value(record).map_err(|error| HarnessError::new(error.to_string()))?;
    util::append_jsonl(&ledger_path(project), &value)?;
    crate::journal::log(
        &format!("comments.{}", record.outcome),
        project,
        vec![
            ("file", Value::from(record.file.as_str())),
            ("line", Value::from(record.line)),
            ("text", Value::from(record.text.as_str())),
            ("by", Value::from(record.by.as_str())),
            ("reason", Value::from(record.reason.as_str())),
        ],
    );
    Ok(())
}

/// Who is doing a review step: the human at their own terminal or channel, or another agent session
/// than the one that wrote the comments. A refusal is exit 4, as for every act only somebody else
/// may take.
pub fn reviewer(task: Option<&Task>, human: bool) -> Result<String> {
    if human {
        return Ok("the human".to_string());
    }
    let refuse = |message: String| Err(HarnessError::refused(message));
    let session = crate::tasks::current_session();
    if session.is_empty() {
        return refuse(
            "which session wrote the comments is not known here (`HARNESS_SESSION`, set by harness's session hook: \
             `harness integrate`), so this cannot count as somebody else. The human can run it, or another agent session"
                .to_string(),
        );
    }
    let Some(task) = task else {
        return refuse(format!(
            "no task in hand records which session wrote these comments, so session {session} cannot be told from the \
             author. Another session with a task in hand can apply it, or the human"
        ));
    };
    if task.session.is_empty() {
        return refuse(
            "the task in hand records no author session, so this session cannot be told from the author. \
             The human can run it, or the task can be taken in hand by the author's session"
                .to_string(),
        );
    }
    if session == task.session {
        return refuse(
            "the session that wrote the comments cannot also be the one that deletes them. Another agent session can, \
             or the human"
                .to_string(),
        );
    }
    Ok(format!("session {session}"))
}

/// Who recorded a keep or a replacement: the session or the human, for the record only.
pub fn actor(human: bool) -> String {
    if human {
        return "the human".to_string();
    }
    let session = crate::tasks::current_session();
    if session.is_empty() {
        "unrecorded session".to_string()
    } else {
        format!("session {session}")
    }
}

/// The comment that covers `line` (1-based), if any.
fn comment_at(path: &str, source: &str, line: usize) -> Option<Comment> {
    read(path, source)
        .into_iter()
        .find(|comment| line >= comment.line && line <= comment.end)
}

/// Record each whole-line suspect of a file as deleted, with the text that was removed.
pub fn record_deleted(
    path: &str,
    source: &str,
    project: Option<&Project>,
    by: &str,
    task: &str,
) -> Result<Vec<Record>> {
    let whole: BTreeSet<usize> = read(path, source)
        .iter()
        .filter(|comment| comment.whole_lines)
        .map(|comment| comment.line)
        .collect();
    let mut written = Vec::new();
    for finding in scan(path, source)? {
        if !whole.contains(&finding.line) {
            continue;
        }
        let record = Record {
            at: util::iso(util::now()),
            file: path.to_string(),
            line: finding.line,
            end: finding.end,
            digest: digest_of(&finding.text),
            text: finding.text,
            outcome: "deleted".to_string(),
            reason: finding.reason,
            by: by.to_string(),
            task: task.to_string(),
            check: None,
        };
        append_record(project, &record)?;
        written.push(record);
    }
    Ok(written)
}

/// Delete the whole-line suspects of a file and record each deleted comment's text. Returns the new
/// source, the removed line count and the records written.
pub fn apply_and_record(
    path: &str,
    source: &str,
    project: Option<&Project>,
    by: &str,
    task: &str,
) -> Result<(String, usize, Vec<Record>)> {
    let (next, removed) = apply_line_deletions(path, source)?;
    if removed == 0 {
        return Ok((next, 0, Vec::new()));
    }
    let written = record_deleted(path, source, project, by, task)?;
    Ok((next, removed, written))
}

/// Record that a finding was kept, with the reviewer's reason.
pub fn keep(
    path: &str,
    source: &str,
    line: usize,
    because: &str,
    project: Option<&Project>,
    by: &str,
    task: &str,
) -> Result<Record> {
    let because = because.trim();
    if because.is_empty() {
        bail!("a kept comment needs a reason: --because \"<why it stays>\"");
    }
    let Some(comment) = comment_at(path, source, line) else {
        bail!("{path}:{line}: no comment there to keep");
    };
    let record = Record {
        at: util::iso(util::now()),
        file: path.to_string(),
        line: comment.line,
        end: comment.end,
        text: comment.text.clone(),
        digest: digest_of(&comment.text),
        outcome: "kept".to_string(),
        reason: because.to_string(),
        by: by.to_string(),
        task: task.to_string(),
        check: None,
    };
    append_record(project, &record)?;
    Ok(record)
}

/// Run a replacement check on a bad sample (it must fail there) and a good one (it must pass there).
/// `{path}` in the command is replaced by each sample, shell-quoted.
pub fn prove_check(command: &str, bad: &Path, good: &Path, cwd: &Path) -> Result<CheckProof> {
    let command = command.trim();
    if command.is_empty() {
        bail!("a replacement needs a check: --check \"<command with {{path}}>\"");
    }
    if !command.contains("{path}") {
        bail!("the check must name the sample with {{path}}, so it runs on both the bad and the good sample");
    }
    for (which, sample) in [("bad", bad), ("good", good)] {
        if !sample.is_file() {
            bail!("no {which} sample at {}", sample.display());
        }
    }
    let run = |sample: &Path| -> i32 {
        let line = command.replace("{path}", &crate::shell::quote(&sample.to_string_lossy()));
        let argv = vec!["sh".to_string(), "-c".to_string(), line];
        util::capture(&argv, cwd, Duration::from_secs(60), &[]).0
    };
    let bad_exit = run(bad);
    let good_exit = run(good);
    if bad_exit == 0 {
        bail!(
            "the check passes on the bad sample {} (exit 0): it does not catch the mistake",
            bad.display()
        );
    }
    if bad_exit >= 126 {
        bail!("the check could not run on the bad sample (exit {bad_exit})");
    }
    if good_exit != 0 {
        bail!("the check fails on the good sample {} (exit {good_exit}): it is not safe to use as a replacement", good.display());
    }
    Ok(CheckProof {
        command: command.to_string(),
        bad: bad.to_string_lossy().into_owned(),
        good: good.to_string_lossy().into_owned(),
        bad_exit,
        good_exit,
    })
}

/// Record that a finding was replaced by a name, a type, an assertion or a lint that is proven on a
/// bad and a good sample.
pub fn replace(
    path: &str,
    source: &str,
    line: usize,
    proof: CheckProof,
    because: &str,
    project: Option<&Project>,
    by: &str,
    task: &str,
) -> Result<Record> {
    let Some(comment) = comment_at(path, source, line) else {
        bail!("{path}:{line}: no comment there to replace");
    };
    let record = Record {
        at: util::iso(util::now()),
        file: path.to_string(),
        line: comment.line,
        end: comment.end,
        text: comment.text.clone(),
        digest: digest_of(&comment.text),
        outcome: "replaced".to_string(),
        reason: because.trim().to_string(),
        by: by.to_string(),
        task: task.to_string(),
        check: Some(proof),
    };
    append_record(project, &record)?;
    Ok(record)
}

/// One line per recorded outcome.
pub fn shown_record(record: &Record) -> String {
    let mut line = format!(
        "{}:{}: {} -> {}",
        record.file, record.line, record.text, record.outcome
    );
    if !record.reason.is_empty() {
        line.push_str(&format!(" ({})", record.reason));
    }
    if let Some(check) = &record.check {
        line.push_str(&format!(
            " [check `{}` fails on {} exit {}, passes on {} exit {}]",
            check.command, check.bad, check.bad_exit, check.good, check.good_exit
        ));
    }
    if !record.by.is_empty() {
        line.push_str(&format!(" by {}", record.by));
    }
    line
}

/// What `harness comments score` prints as JSON.
pub fn score_json(score: &Score) -> Value {
    serde_json::json!({
        "precision": score.precision(),
        "recall": score.recall(),
        "tp": score.tp,
        "fp": score.fp,
        "fn": score.fn_,
        "tn": score.tn,
        "total": score.total,
    })
}

/// One labelled comment in the measurement sample.
#[derive(Debug, Clone, Deserialize)]
pub struct Labelled {
    pub path: String,
    pub source: String,
    /// `true` when a reader calls the comment a restatement.
    pub restatement: bool,
}

/// Precision and recall of [`scan`] on a labelled sample.
#[derive(Debug, Clone, PartialEq)]
pub struct Score {
    pub total: usize,
    pub tp: usize,
    pub fp: usize,
    pub fn_: usize,
    pub tn: usize,
}

impl Score {
    pub fn precision(&self) -> f64 {
        let denom = self.tp + self.fp;
        if denom == 0 {
            0.0
        } else {
            self.tp as f64 / denom as f64
        }
    }

    pub fn recall(&self) -> f64 {
        let denom = self.tp + self.fn_;
        if denom == 0 {
            0.0
        } else {
            self.tp as f64 / denom as f64
        }
    }
}

/// One labelled comment the scanner did not call the way the reader did, with the gate that decided it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Miss {
    pub path: String,
    pub text: String,
    /// `missed` for a restatement nobody flagged, `wrong` for a keep that was flagged.
    pub kind: &'static str,
    pub gate: String,
    /// For a missed restatement: whether word overlap would have passed it had the gate above opened.
    /// `None` when it would have passed; `Some(word)` names a word the statement below does not say,
    /// and an empty string means the comment says nothing the statement could hold.
    pub overlap: Option<String>,
}

/// Why the scanner disagreed with the reader on each sample it got wrong. A missed restatement names
/// the gate that kept it, so "would more verbs help?" is a count and not a guess.
pub fn misses(samples: &[Labelled]) -> Vec<Miss> {
    let mut out = Vec::new();
    for sample in samples {
        let judged = judgements(&sample.path, &sample.source);
        let flagged = judged
            .iter()
            .any(|(_, judgement)| matches!(judgement, Judgement::Suspect(_)));
        if sample.restatement == flagged {
            continue;
        }
        // The comment that decided it: the one flagged, or the last one read.
        let at = judged
            .iter()
            .find(|(_, judgement)| matches!(judgement, Judgement::Suspect(_)))
            .or_else(|| judged.last());
        let (text, gate) = match at {
            Some((finding, judgement)) => (finding.text.clone(), judgement.gate()),
            None => (String::new(), "no comment is read in this file".to_string()),
        };
        let lines: Vec<&str> = sample.source.lines().collect();
        let overlap = at.and_then(|(finding, _)| {
            let mark = match family(&sample.path)? {
                Family::Slash => "//",
                Family::Hash => "#",
                Family::Dash => "--",
            };
            let yaml = matches!(
                sample
                    .path
                    .rsplit('.')
                    .next()
                    .unwrap_or("")
                    .to_lowercase()
                    .as_str(),
                "yml" | "yaml"
            );
            overlap_misses(
                &finding.text,
                &statement_below(&lines, finding.end, mark, 12, yaml),
            )
        });
        out.push(Miss {
            path: sample.path.clone(),
            text,
            kind: if sample.restatement {
                "missed"
            } else {
                "wrong"
            },
            gate,
            overlap,
        });
    }
    out
}

/// How many samples each gate decided wrongly, the commonest first: the evidence for or against
/// widening a rule.
pub fn by_gate(misses: &[Miss]) -> Vec<(String, usize)> {
    let mut counted: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for miss in misses {
        *counted.entry(miss.gate.clone()).or_default() += 1;
    }
    let mut out: Vec<(String, usize)> = counted.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    out
}

/// Score the scanner on labelled samples: flagged restatements are true positives, flagged keeps are
/// false positives, unflagged restatements are missed.
pub fn score(samples: &[Labelled]) -> Result<Score> {
    let mut score = Score {
        total: samples.len(),
        tp: 0,
        fp: 0,
        fn_: 0,
        tn: 0,
    };
    for sample in samples {
        let flagged = !scan(&sample.path, &sample.source)?.is_empty();
        match (sample.restatement, flagged) {
            (true, true) => score.tp += 1,
            (true, false) => score.fn_ += 1,
            (false, true) => score.fp += 1,
            (false, false) => score.tn += 1,
        }
    }
    Ok(score)
}

/// Load a labelled sample file: a JSON array of [`Labelled`], or an object with `samples`.
pub fn load_labelled(path: &Path) -> Result<Vec<Labelled>> {
    let text = fs::read_to_string(path)
        .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))?;
    let list = match &value {
        Value::Array(items) => items.clone(),
        Value::Object(map) => map
            .get("samples")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let samples: Vec<Labelled> = list
        .into_iter()
        .map(|item| {
            serde_json::from_value(item)
                .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))
        })
        .collect::<Result<Vec<_>>>()?;
    if samples.is_empty() {
        bail!("{}: no labelled samples", path.display());
    }
    Ok(samples)
}

pub fn shown_miss(miss: &Miss) -> String {
    let overlap = match &miss.overlap {
        None => "; word overlap would pass it".to_string(),
        Some(word) if word.is_empty() => {
            "; word overlap stops it too: it says nothing the statement could hold".to_string()
        }
        Some(word) => format!("; word overlap stops it too: the statement does not say {word:?}"),
    };
    format!(
        "{} {}: {} ({}{})",
        miss.kind, miss.path, miss.text, miss.gate, overlap
    )
}

/// Of the misses, how many a wider gate could not reach anyway because word overlap stops them too.
pub fn stopped_by_overlap(misses: &[Miss]) -> usize {
    misses
        .iter()
        .filter(|miss| miss.kind == "missed" && miss.overlap.is_some())
        .count()
}

pub fn shown_score(score: &Score) -> String {
    format!(
        "precision={:.3} recall={:.3} tp={} fp={} fn={} tn={} total={}",
        score.precision(),
        score.recall(),
        score.tp,
        score.fp,
        score.fn_,
        score.tn,
        score.total
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn suspects(path: &str, source: &str) -> Vec<String> {
        scan(path, source)
            .unwrap()
            .into_iter()
            .map(|finding| finding.text)
            .collect()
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
            (
                "a.py",
                "# Set after 14:00 because the supplier resets at noon\nreset_at = time(14)\n",
            ),
            (
                "a.py",
                "# Set the offset\n# the supplier counts from one\noffset = 1\n",
            ),
            (
                "a.py",
                "# Create the order only once\norder = create_order()\n",
            ),
            ("a.go", "// Update timeout, in seconds\ntimeout = 30\n"),
            ("a.ts", "// 更新订单\norder.update()\n"),
            ("a.py", "# Create users\n\nusers = []\n"),
            ("a.py", "# Users\nusers = []\n"),
            ("a.rs", "// Creating a stream\nfn create_stream() {}\n"),
            ("a.py", "# For use with users\nusers = []\n"),
            ("a.go", "//export Set\nfunc Set() {}\n"),
            (
                "a.go",
                "// Set sets the counter.\nfunc (c *Counter) Set(n int) {}\n",
            ),
            (
                "a.go",
                "\t// Next returns the next token.\n\tNext() Token\n",
            ),
            ("a.py", "# Set of users\nusers = set()\n"),
            ("a.py", "# Add users?\nusers.add(user)\n"),
            ("a.py", "# --- add users ---\nusers.add(user)\n"),
            ("a.rs", "/// Returns the order.\nfn order() {}\n"),
            (
                "a.js",
                "// eslint-disable-next-line no-console\nconsole.log(a)\n",
            ),
        ] {
            assert_eq!(suspects(path, source), Vec::<String>::new(), "{source}");
        }
        assert_eq!(
            suspects(
                "a.ts",
                "// Create the refund service\nconst refundService = new RefundService();\n"
            )
            .len(),
            1
        );
        assert_eq!(
            suspects("a.sql", "-- Get the orders\nSELECT * FROM orders;\n").len(),
            1
        );
        assert_eq!(suspects("a.py", "# TODO\nx = 1\n").len(), 1);
    }

    #[test]
    fn what_only_looks_like_a_comment_is_not_read() {
        for (path, source) in [
            (
                "README.md",
                "# Create a project\nCreate a project with init.\n",
            ),
            (
                "a.py",
                "text = \"\"\"\n# Update orders\nupdate orders\n\"\"\"\n",
            ),
            (
                "a.sh",
                "cat > x.sh <<'EOF'\n# Update orders\nupdate orders\nEOF\n",
            ),
            ("a.sh", "awk '\n# Print orders\nprint orders\n'\n"),
            ("a.rs", "let a = r#\"\n// Set counter\ncounter = 1\n\"#;\n"),
            ("a.ts", "const a = `\n// Set counter\ncounter = 1\n`;\n"),
        ] {
            assert_eq!(suspects(path, source), Vec::<String>::new(), "{source}");
            assert_eq!(
                apply_line_deletions(path, source).unwrap(),
                (source.to_string(), 0)
            );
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
        let texts = |before| {
            scan_added("a.py", before, &now)
                .unwrap()
                .into_iter()
                .map(|finding| finding.text)
                .collect::<Vec<_>>()
        };
        assert_eq!(texts(Some(old)), ["Set offset"]);
        assert_eq!(texts(None).len(), 2, "a new file is all of it new");
    }

    #[test]
    fn a_two_line_reason_comment_is_kept_whole() {
        // Regression: the scanner judged by the first line alone and deleted line one of a two-line
        // comment whose second line gave the reason.
        for (path, source) in [
            ("a.py", "# Set the offset\n  # offset: the supplier counts from one\noffset = 1\n"),
            ("a.py", "# Set the offset\n#\n# because the supplier counts from one\noffset = 1\n"),
            ("a.py", "# Set the offset\n\n# the supplier counts from one\noffset = 1\n"),
            ("a.py", "# Set the offset\n# (the supplier counts from one)\noffset = 1\n"),
            ("a.py", "def f():\n    # Set the offset\n# offset: the supplier counts from one\n    offset = 1\n"),
            ("a.sh", "# Set the offset\n# offset: the supplier counts from one\noffset=1\n"),
            ("a.yml", "# Set the offset\n# offset: the supplier counts from one\noffset: 1\n"),
        ] {
            assert_eq!(suspects(path, source), Vec::<String>::new(), "{source}");
            assert_eq!(apply_line_deletions(path, source).unwrap(), (source.to_string(), 0), "{source}");
        }
        // The same shape with a plain restatement on both lines still goes whole.
        let restatement = "# Create the refund\n# service\nrefund_service = 1\n";
        assert_eq!(
            apply_line_deletions("a.py", restatement).unwrap(),
            ("refund_service = 1\n".to_string(), 2)
        );
    }

    #[test]
    fn hash_lines_inside_strings_are_not_comments() {
        // Regression: a `#` line inside a multi-line string or block scalar was read as a comment.
        for (path, source) in [
            (
                "a.py",
                "text = \"\"\"\n# Update orders\nupdate orders\n\"\"\"\n",
            ),
            ("a.py", "s = 'hello \\\n# Update orders\nupdate orders'\n"),
            (
                "a.sh",
                "cat > x.sh <<'EOF'\n# Update orders\nupdate orders\nEOF\n",
            ),
            ("a.sh", "MSG=\"hello\n# Update orders\nupdate orders\"\n"),
            ("a.sh", "echo \"hello\n# Update orders\nupdate orders\"\n"),
            ("a.yml", "script: |\n  # Update orders\n  update orders\n"),
            ("a.yml", "script: >-\n  # Update orders\n  update orders\n"),
            (
                "a.yml",
                "message: \"hello\n  # Update orders\n  update orders\"\n",
            ),
            (
                "a.yml",
                "message: 'hello\n  # Update orders\n  update orders'\n",
            ),
            (
                "a.rb",
                "s = <<~TEXT\n  # Update orders\n  update orders\nTEXT\n",
            ),
            ("a.rb", "s = \"hello\n# Update orders\nupdate orders\"\n"),
            ("a.rb", "=begin\n# Update orders\nupdate orders\n=end\n"),
            ("a.go", "s := `hello\n// Update orders\nupdate orders`\n"),
            ("a.lua", "local s = [[\n-- Update orders\nupdate orders]]\n"),
            (
                "a.php",
                "$s = <<<EOT\n# Update orders\nupdate orders\nEOT;\n",
            ),
            ("a.cs", "var s = @\"\n// Update orders\nupdate orders\";\n"),
            (
                "a.java",
                "String s = \"\"\"\n// Update orders\nupdate orders\"\"\";\n",
            ),
            (
                "a.swift",
                "let s = \"\"\"\n// Update orders\nupdate orders\n\"\"\"\n",
            ),
        ] {
            assert_eq!(suspects(path, source), Vec::<String>::new(), "{source}");
            assert_eq!(
                apply_line_deletions(path, source).unwrap(),
                (source.to_string(), 0),
                "{source}"
            );
        }
        // A real comment right after the string is still read.
        let after = "text = \"\"\"\n# Update orders\nupdate orders\n\"\"\"\n# Update orders\nupdate_orders()\n";
        assert_eq!(suspects("a.py", after), ["Update orders"]);
    }

    #[test]
    fn markdown_headings_and_headings_over_code_are_skipped() {
        for (path, source) in [
            (
                "README.md",
                "# Create a project\nCreate a project with init.\n",
            ),
            ("docs/guide.md", "# Update orders\nupdate orders\n"),
            ("notes.markdown", "# Set the offset\noffset = 1\n"),
            ("a.py", "# Create users\n\nusers = []\n"),
            ("a.rs", "// Set the offset\n\nfn set_offset() {}\n"),
            (
                "a.py",
                "# Set the offset\n#\n# why: the supplier counts from one\noffset = 1\n",
            ),
        ] {
            assert_eq!(suspects(path, source), Vec::<String>::new(), "{source}");
            assert_eq!(
                apply_line_deletions(path, source).unwrap(),
                (source.to_string(), 0),
                "{source}"
            );
        }
    }

    #[test]
    fn the_whole_statement_below_is_compared_not_one_line() {
        // The comment's words are spread across a multi-line statement: still a restatement.
        let spread = "// Create the refund service\nconst refundService = new RefundService(\n  options,\n);\n";
        assert_eq!(suspects("a.ts", spread), ["Create the refund service"]);
        let continued = "# Update the order status\norder.status = (\n    status\n)\n";
        assert_eq!(suspects("a.py", continued), ["Update the order status"]);
        // A word on a second line of the statement can keep a comment too.
        let extra = "// Update the orders\nupdate(\n  orders, invoices\n);\n";
        assert_eq!(suspects("a.ts", extra), ["Update the orders"]);
        // A two-line comment is judged as a whole: a word only on line two must be in the code too.
        let two = "# Update the orders\n# before the retry\nupdate(orders)\n";
        assert_eq!(suspects("a.py", two), Vec::<String>::new());
        let two_ok = "# Update the orders\n# and the invoices\nupdate(orders, invoices)\n";
        assert_eq!(
            suspects("a.py", two_ok),
            ["Update the orders and the invoices"]
        );
        let two_missing = "# Update the orders\n# and the invoices\nupdate(orders)\n";
        assert_eq!(
            suspects("a.py", two_missing),
            Vec::<String>::new(),
            "invoices is not in the code"
        );
    }

    #[test]
    fn the_author_session_cannot_apply_and_the_human_or_another_session_can() {
        use crate::testutil::Home;
        let mut home = Home::new("comments-reviewer-");
        let mut task = Task {
            id: "T-1".to_string(),
            session: "author".to_string(),
            ..Task::default()
        };
        // The author's own session is refused, with exit 4.
        home.set_more("HARNESS_SESSION", "author");
        let refused = reviewer(Some(&task), false).unwrap_err();
        assert_eq!(
            refused.exit_code,
            crate::util::EXIT_DENY,
            "{}",
            refused.message
        );
        assert!(
            refused
                .message
                .contains("cannot also be the one that deletes"),
            "{}",
            refused.message
        );
        // No session, no task, or a task with no recorded author: nobody can be told apart.
        home.set_more("HARNESS_SESSION", "");
        assert_eq!(
            reviewer(Some(&task), false).unwrap_err().exit_code,
            crate::util::EXIT_DENY
        );
        home.set_more("HARNESS_SESSION", "reviewer");
        assert_eq!(
            reviewer(None, false).unwrap_err().exit_code,
            crate::util::EXIT_DENY
        );
        task.session.clear();
        assert_eq!(
            reviewer(Some(&task), false).unwrap_err().exit_code,
            crate::util::EXIT_DENY
        );
        // Another session, or the human, may.
        task.session = "author".to_string();
        assert_eq!(reviewer(Some(&task), false).unwrap(), "session reviewer");
        home.set_more("HARNESS_SESSION", "author");
        assert_eq!(reviewer(Some(&task), true).unwrap(), "the human");
    }

    #[test]
    fn apply_records_the_deleted_text_and_the_other_outcomes_are_recorded_too() {
        use crate::testutil::Home;
        let home = Home::new("comments-record-");
        let project = Project::new(home.dir.path().join("repo"));
        std::fs::create_dir_all(&project.root).unwrap();
        let source = "// Increment the counter\ncounter += 1;\n// Why: the supplier counts from one\noffset = 1;\n# TODO\nx = 1\n";
        let (next, removed, written) =
            apply_and_record("a.rs", source, Some(&project), "session reviewer", "T-1").unwrap();
        assert_eq!(removed, 1);
        assert!(!next.contains("Increment"));
        assert_eq!(written.len(), 1);
        assert_eq!(written[0].outcome, "deleted");
        assert_eq!(written[0].text, "Increment the counter");
        assert_eq!(written[0].line, 1);
        assert_eq!(written[0].by, "session reviewer");
        // Kept: a reason is required.
        assert!(keep(
            "a.rs",
            source,
            3,
            "  ",
            Some(&project),
            "session reviewer",
            "T-1"
        )
        .is_err());
        let kept = keep(
            "a.rs",
            source,
            3,
            "gives the reason the supplier counts from one",
            Some(&project),
            "session reviewer",
            "T-1",
        )
        .unwrap();
        assert_eq!(kept.outcome, "kept");
        assert_eq!(kept.text, "Why: the supplier counts from one");
        // Replaced: only with a proof on a bad and a good sample.
        let dir = home.dir.path().join("samples");
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("bad.py");
        let good = dir.join("good.py");
        std::fs::write(&bad, "# Increment the counter\ncounter += 1\n").unwrap();
        std::fs::write(&good, "counter += 1\n").unwrap();
        // A check that passes on the bad sample is refused.
        assert!(prove_check("true # {path}", &bad, &good, &dir).is_err());
        // A check that fails on the good sample is refused.
        assert!(prove_check("grep -q Increment {path}", &bad, &good, &dir).is_err());
        // A check without {path} is refused.
        assert!(prove_check("grep -q Increment bad.py", &bad, &good, &dir).is_err());
        let proof = prove_check("! grep -q Increment {path}", &bad, &good, &dir).unwrap();
        assert_ne!(proof.bad_exit, 0);
        assert_eq!(proof.good_exit, 0);
        let replaced = replace(
            "a.rs",
            source,
            1,
            proof,
            "a lint forbids restating comments",
            Some(&project),
            "session reviewer",
            "T-1",
        )
        .unwrap();
        assert_eq!(replaced.outcome, "replaced");
        assert!(replaced.check.is_some());
        // The ledger holds all three, and the journal saw each outcome.
        let all = records(Some(&project));
        let outcomes: Vec<&str> = all.iter().map(|record| record.outcome.as_str()).collect();
        assert_eq!(outcomes, ["deleted", "kept", "replaced"]);
        assert!(shown_record(&all[0]).contains("-> deleted"));
        assert!(shown_record(&all[1]).contains("gives the reason"));
        assert!(shown_record(&all[2]).contains("fails on"));
    }

    #[test]
    fn precision_and_recall_are_counted_on_labelled_samples() {
        let samples = vec![
            Labelled {
                path: "a.py".to_string(),
                source: "# Increment the counter\ncounter += 1\n".to_string(),
                restatement: true,
            },
            // A restatement the English verb list does not know: missed, so recall is below 1.
            Labelled {
                path: "a.py".to_string(),
                source: "# 更新订单\norder.update()\n".to_string(),
                restatement: true,
            },
            Labelled {
                path: "a.py".to_string(),
                source: "# Set the offset\n# because the supplier counts from one\noffset = 1\n"
                    .to_string(),
                restatement: false,
            },
            Labelled {
                path: "a.py".to_string(),
                source: "# Why: the supplier counts from one\noffset = 1\n".to_string(),
                restatement: false,
            },
        ];
        let score = score(&samples).unwrap();
        assert_eq!((score.tp, score.fp, score.fn_, score.tn), (1, 0, 1, 2));
        assert_eq!(score.total, 4);
        assert!((score.precision() - 1.0).abs() < f64::EPSILON);
        assert!((score.recall() - 0.5).abs() < f64::EPSILON);
        assert!(shown_score(&score).contains("precision=1.000 recall=0.500"));
    }

    #[test]
    fn a_heading_over_a_block_is_not_a_restatement_of_the_statement_below() {
        // Regression, found on this repository's own code: a two-word heading whose first word is
        // also a verb ("build flags", "export refusals") was deleted as a restatement. Two of the
        // three findings on 1,109 files were this shape.
        for (path, source) in [
            // The matching words are only inside a string the statement carries.
            ("a.py", "# build flags\ncode, changed, _ = self.key(repo, base_args + (\"--build-flag\", \"NODE_ENV=production\"))\n"),
            // The statement names a refusal; it does not export anything.
            ("a.rs", "// export refusals\nlet approval_refusal = &report[\"approval_refusal\"];\n"),
            ("a.py", "# check the_results\nmy_results = run()\n"),
        ] {
            assert_eq!(suspects(path, source), Vec::<String>::new(), "{source}");
            assert_eq!(apply_line_deletions(path, source).unwrap(), (source.to_string(), 0), "{source}");
        }
        // A comment that points at a thing of the statement still tells it what to do.
        assert_eq!(
            suspects("a.rs", "// Drop the open items.\nlet no_items = full;\n"),
            ["Drop the open items."]
        );
        // With no determiner it tells the statement only when the statement says its verb too.
        assert_eq!(
            suspects("a.py", "# Update orders\nupdate orders()\n"),
            ["Update orders"]
        );
        // Saying every part of one of the statement's names is naming its thing; half of one is not.
        assert_eq!(
            suspects("a.py", "# set user_offset\nuser_offset = 1\n"),
            ["set user_offset"]
        );
        assert_eq!(
            suspects("a.py", "# set offset\nuser_offset = 1\n"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn what_a_string_holds_is_not_what_the_statement_says() {
        assert_eq!(
            outside_strings("key(\"--build-flag\")").contains("build"),
            false
        );
        assert_eq!(outside_strings("let build = 1;").contains("build"), true);
        // A quote inside a string does not end it early, and a backtick string counts too.
        assert_eq!(
            outside_strings("a(\"x \\\" build\")").contains("build"),
            false
        );
        assert_eq!(outside_strings("a(`build`)").contains("build"), false);
    }

    #[test]
    fn each_gate_is_named_so_a_miss_says_which_rule_would_have_to_change() {
        let gate = |text: &str, code: &str| judge(text, code).gate();
        assert_eq!(
            gate("Increment the counter", "counter += 1;"),
            "restates the statement below"
        );
        assert_eq!(
            gate("Why: the supplier counts from one", "offset = 1;"),
            "gives a reason, a rule or a link"
        );
        assert_eq!(
            gate("Add users?", "users.add(user)"),
            "a question, not a telling"
        );
        assert_eq!(
            gate("## add users", "users.add(user)"),
            "a drawn rule, not a sentence"
        );
        assert_eq!(
            gate("Creating a stream", "fn create_stream() {}"),
            "a gerund, a heading over what follows"
        );
        assert_eq!(
            gate("Set of users", "users = set()"),
            "a noun phrase, a heading over what follows"
        );
        assert_eq!(
            gate("Maximum width for this line", "width = self.width"),
            "opens with no verb any statement can be told with"
        );
        assert_eq!(
            gate("export refusals", "let approval_refusal = 1;"),
            "names no thing of the statement below, only part of one (refusals), so it labels the lines under it"
        );
        // The same words, where the statement's own name is the whole of it: a restatement.
        assert_eq!(
            gate("export refusals", "let refusals = 1;"),
            "restates the statement below"
        );
        assert_eq!(
            gate("Update the orders and the invoices", "update(orders)"),
            "the statement below does not say \"invoices\""
        );
        assert_eq!(
            gate("TODO", "x = 1"),
            "empty marker; turn into a task or delete"
        );
    }

    #[test]
    fn whether_a_wider_verb_list_could_reach_a_miss_is_asked_of_word_overlap_alone() {
        // The opening word counts as a verb the list already knows: that is what widening it does.
        assert_eq!(
            overlap_misses(
                "Maximum width for this line",
                "width = self.width - len(indent)"
            ),
            Some("line".to_string())
        );
        assert_eq!(
            overlap_misses("Nope, this line is full", "break"),
            Some("line".to_string())
        );
        // A stem is reported as the comment spells it, so a reader can find the word in the text.
        assert_eq!(
            overlap_misses("Update the invoices", "update(orders)"),
            Some("invoices".to_string())
        );
        // Overlap would pass this one, so only the gate above it keeps the comment.
        assert_eq!(
            overlap_misses("Squeeze the chunk", "chunk = squeeze(chunk)"),
            None
        );
        // A comment that says nothing the statement could hold is reported as such.
        assert_eq!(overlap_misses("Set", "x = 1"), Some(String::new()));
        // On the shipped sample every missed restatement is stopped by overlap as well, so more
        // verbs buy no recall: the answer to the page's open question, as a count.
        let samples = load_labelled(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/comments/labelled.json"),
        )
        .unwrap();
        let found = misses(&samples);
        let missed = found.iter().filter(|miss| miss.kind == "missed").count();
        assert_eq!(missed, 12, "{found:?}");
        assert_eq!(
            stopped_by_overlap(&found),
            missed,
            "a wider verb gate would reach one of these: {found:?}"
        );
        assert!(
            by_gate(&found)
                .iter()
                .any(|(gate, count)| gate.contains("no verb") && *count == 8),
            "{:?}",
            by_gate(&found)
        );
        assert!(
            shown_miss(&found[0]).contains("word overlap stops it too"),
            "{}",
            shown_miss(&found[0])
        );
    }

    #[test]
    fn a_finding_a_reviewer_already_answered_is_not_reported_again() {
        use crate::testutil::Home;
        let home = Home::new("comments-unsettled-");
        let project = Project::new(home.dir.path().join("repo"));
        std::fs::create_dir_all(&project.root).unwrap();
        let source = "// Increment the counter
counter += 1;
";
        let found = || scan("a.rs", source).unwrap();
        assert_eq!(
            unsettled(Some(&project), "a.rs", found()).len(),
            1,
            "nothing is recorded yet"
        );
        keep(
            "a.rs",
            source,
            1,
            "the counter is a wire field",
            Some(&project),
            "session reviewer",
            "T-1",
        )
        .unwrap();
        assert!(
            unsettled(Some(&project), "a.rs", found()).is_empty(),
            "a kept comment is answered"
        );
        // The answer follows the text, not the line, and it does not cover another file.
        let moved = format!(
            "let a = 1;
{source}"
        );
        assert!(unsettled(Some(&project), "a.rs", scan("a.rs", &moved).unwrap()).is_empty());
        assert_eq!(
            unsettled(Some(&project), "b.rs", scan("b.rs", source).unwrap()).len(),
            1
        );
        // `scan` itself still reports it: only the reviewer's record hides it.
        assert_eq!(found().len(), 1);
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
        assert_eq!(
            apply_line_deletions("a.py", two).unwrap(),
            ("a = 1\r\nrefund_service = 1\r\n".to_string(), 2)
        );
        let kept = "# Set the offset\n# because the supplier counts from one\noffset = 1\n";
        assert_eq!(apply_line_deletions("a.py", kept).unwrap().1, 0);
    }
}
