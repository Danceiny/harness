//! Reading a shell command line the way a careful reviewer does.
//!
//! The authorization gate has to tell `npm publish` from `git commit -m "fix the
//! npm publish step"`, and it still has to see the publish inside `bash -c '…'`,
//! `sudo …`, `$( … )` or `ssh host '…'`. So a command line is split into the
//! *simple commands* it will run: each with its words (quotes removed), the
//! variables set for it, its redirections, what is fed to its standard input, the
//! directory it runs in and the machine it runs on.
//!
//! This is a reader, not a shell. Nothing is executed, and nothing is expanded
//! beyond `~`, `$HOME` and variables the line sets itself. Constructs it does not
//! know stay plain words, and it never fails: text it cannot read comes back as
//! one opaque command.
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A substitution inside `bash -c` inside `ssh` …: deeper than anyone writes by hand.
pub const MAX_DEPTH: usize = 6;

/// An ordered `name → value` map: JSON like a Python dict, insertion-ordered like one too.
pub type Bindings = Map<String, Value>;

fn bind(map: &mut Bindings, name: &str, value: impl Into<String>) {
    map.insert(name.to_string(), Value::from(value.into()));
}

fn lookup<'map>(map: &'map Bindings, name: &str) -> Option<&'map str> {
    map.get(name).and_then(Value::as_str)
}

/// One simple command the line will run.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Segment {
    /// The command's words, quotes removed; `words[0]` names the program.
    pub words: Vec<String>,
    /// The program as it was written (a path, when one was given).
    pub program: String,
    /// `NAME=value` set for this command only.
    pub env: Bindings,
    /// `(operator, target)` pairs, as written.
    pub redirects: Vec<(String, String)>,
    /// Text fed to it: here-documents, here-strings, an `echo` before a pipe.
    pub stdin: String,
    /// Files fed to it (`< file`, `cat file |`), as written.
    pub inputs: Vec<String>,
    /// Where it runs when that is another machine (`ssh host`), else empty.
    pub remote: String,
    /// The directory it runs in, empty when the line does not say.
    pub cwd: String,
    /// The variables the line had set when this command was read.
    pub variables: Bindings,
    /// What the command was written behind and the reader looked through: a wrapper (`sudo`,
    /// `env`, `timeout`, `xargs`), a runner (`dotenv run`, `mise exec`), `python -m`, or `harness`
    /// running a command. Empty for a command written as itself.
    pub through: Vec<String>,
}

impl Segment {
    /// A stretch the reader went no further into, when this segment is one: why it is not
    /// read, and its text.
    pub fn unread(&self) -> Option<(&str, &str)> {
        (self.program.is_empty() && !self.through.is_empty()).then(|| {
            (
                self.through[0].as_str(),
                self.words.first().map(String::as_str).unwrap_or(""),
            )
        })
    }

    /// [`Segment::unread`] for a segment known to be one.
    pub(crate) fn expect_unread(&self) -> (&str, &str) {
        self.unread().expect("an unread stretch")
    }

    /// The rule the gate refuses an unread stretch under: its own when it is written too
    /// deep, and the line's otherwise.
    pub fn unread_rule(&self) -> &'static str {
        if self
            .unread()
            .is_some_and(|(why, _)| why.ends_with("commands deep"))
        {
            "unreadable-depth"
        } else {
            "unreadable-line"
        }
    }

    fn new(
        words: Vec<String>,
        program: &str,
        env: &Bindings,
        redirects: Vec<(String, String)>,
        stdin: String,
        inputs: Vec<String>,
        scope: &Scope,
        through: &[String],
    ) -> Self {
        Self {
            words,
            program: program.to_string(),
            env: env.clone(),
            redirects,
            stdin,
            inputs,
            remote: scope.remote.clone(),
            cwd: scope.cwd.clone(),
            variables: scope.variables.clone(),
            through: through.to_vec(),
        }
    }

    /// The program's name: `words[0]`, or empty for a bare redirection.
    pub fn name(&self) -> &str {
        self.words.first().map(String::as_str).unwrap_or("")
    }

    /// Everything after the program's name.
    pub fn args(&self) -> &[String] {
        &self.words[1.min(self.words.len())..]
    }

    /// Inline program text or literal output arguments. Shell wrappers already have nested segments.
    pub(crate) fn inline_source(&self) -> Option<String> {
        let name = self.name();
        if matches!(name, "echo" | "printf") {
            return Some(self.args().join(" "));
        }
        let flags: &[&str] = if is_python(name) {
            &["-c"]
        } else if matches!(name, "node" | "nodejs" | "ruby" | "perl") {
            &["-e", "--eval"]
        } else {
            return None;
        };
        self.args()
            .windows(2)
            .find(|pair| flags.contains(&pair[0].as_str()))
            .map(|pair| pair[1].clone())
    }

    /// The command written out: one space between words, quotes only where a word needs them.
    pub fn text(&self) -> String {
        let mut parts: Vec<String> = self.words.iter().map(|word| quote(word)).collect();
        for (operator, target) in &self.redirects {
            if operator.starts_with("<<") && operator != "<<<" {
                parts.push(operator.clone());
            } else {
                parts.push(format!("{} {}", operator, quote(target)));
            }
        }
        parts.join(" ")
    }

    /// `text` with the variables set for the command in front, as they were written.
    pub fn full(&self) -> String {
        let prefix = self
            .env
            .iter()
            .map(|(name, value)| format!("{}={}", name, quote(value.as_str().unwrap_or_default())))
            .collect::<Vec<_>>()
            .join(" ");
        if prefix.is_empty() {
            self.text()
        } else {
            format!("{} {}", prefix, self.text())
        }
    }
}

/// The text after a program's name: the words of one simple command.
fn with_name(name: &str, rest: &[String]) -> Vec<String> {
    let mut words = Vec::with_capacity(rest.len() + 1);
    words.push(name.to_string());
    words.extend(rest.iter().cloned());
    words
}

/// Whether a program's name is Python's, with a version or without: `python3.12`. Any numeral will do.
pub fn is_python(name: &str) -> bool {
    name.strip_prefix("python")
        .is_some_and(|version| version.chars().all(|c| c.is_numeric() || c == '.'))
}

/// `'a b'` — the word written the way a shell would have to write it.
pub fn quote(word: &str) -> String {
    if !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./~^[]{}*?!$-".contains(c))
    {
        return word.to_string();
    }
    format!("'{}'", word.replace('\'', "'\\''"))
}

static VARIABLE: OnceLock<Regex> = OnceLock::new();

/// `~`, `$HOME` and the variables the line set itself, written out; anything else stays as written.
pub fn expand(word: &str, variables: Option<&Bindings>) -> String {
    let home = home_dir();
    let mut value = word.to_string();
    if value == "~" || value.starts_with("~/") {
        value = format!("{}{}", home, &value[1..]);
    }
    if !value.contains('$') {
        return value;
    }
    let variable = VARIABLE.get_or_init(|| {
        Regex::new(r"\$(?:\{([A-Za-z_][A-Za-z0-9_]*)\}|([A-Za-z_][A-Za-z0-9_]*))")
            .expect("variable pattern")
    });
    variable
        .replace_all(&value, |caps: &regex::Captures| {
            let name = caps
                .get(1)
                .or_else(|| caps.get(2))
                .map(|found| found.as_str())
                .unwrap_or("");
            if let Some(found) = variables.and_then(|variables| lookup(variables, name)) {
                return found.to_string();
            }
            if name == "HOME" {
                return home.clone();
            }
            if matches!(name, "TMPDIR" | "USER" | "XDG_CONFIG_HOME") {
                if let Ok(found) = std::env::var(name) {
                    if !found.is_empty() {
                        return found;
                    }
                }
            }
            caps[0].to_string()
        })
        .into_owned()
}

/// `$HOME`, else the operating system's idea of the user's home.
pub(crate) fn home_dir() -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() => home,
        _ => crate::paths::user_home().to_string_lossy().into_owned(),
    }
}

/// The absolute path a word names for this command, symlinks resolved; empty when the line does not say.
pub fn resolve(word: &str, segment: &Segment) -> String {
    let value = expand(word, Some(&segment.variables));
    if value.is_empty() || value.contains('$') || value.contains('`') {
        return String::new();
    }
    let mut path = value;
    if !path.starts_with('/') {
        if segment.cwd.is_empty() {
            return String::new();
        }
        path = join_path(&segment.cwd, &path);
    }
    realpath(&path)
}

/// `os.path.join` on two text paths: an absolute second path wins.
pub(crate) fn join_path(head: &str, tail: &str) -> String {
    if head.is_empty() || tail.starts_with('/') {
        return tail.to_string();
    }
    if head.ends_with('/') {
        format!("{}{}", head, tail)
    } else {
        format!("{}/{}", head, tail)
    }
}

/// `os.path.basename`: the part after the last `/`, empty for a path that ends in one.
fn basename(path: &str) -> &str {
    match path.rfind('/') {
        Some(at) => &path[at + 1..],
        None => path,
    }
}

/// `os.path.normpath`: `a/b` without `.` and `..`, the way a shell reads it; `//x` keeps its double slash.
pub(crate) fn normpath(path: &str) -> String {
    let double = path.starts_with("//") && !path.starts_with("///");
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for component in path.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                if !parts.is_empty() && parts.last() != Some(&"..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if absolute || double {
        format!("/{}{}", if double { "/" } else { "" }, joined)
    } else if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}

/// `os.path.realpath`: symlinks resolved as far as they exist, `..` popped lexically.
pub(crate) fn realpath(path: &str) -> String {
    let mut seen: std::collections::HashMap<String, Option<String>> =
        std::collections::HashMap::new();
    let (mut resolved, rest) = if let Some(rest) = path.strip_prefix('/') {
        ("/".to_string(), rest.to_string())
    } else {
        (String::new(), path.to_string())
    };
    join_realpath(&mut resolved, &rest, &mut seen).0
}

/// The body of `posixpath._joinrealpath`: walks components, follows links, keeps what it cannot read.
fn join_realpath(
    path: &mut String,
    rest: &str,
    seen: &mut std::collections::HashMap<String, Option<String>>,
) -> (String, bool) {
    let mut rest = rest.to_string();
    while !rest.is_empty() {
        let (name, tail) = match rest.split_once('/') {
            Some((name, tail)) => (name.to_string(), tail.to_string()),
            None => (rest.clone(), String::new()),
        };
        rest = tail;
        if name.is_empty() || name == "." {
            continue;
        }
        if name == ".." {
            if path.is_empty() {
                *path = "..".to_string();
            } else {
                let (head, last) = split_path(path);
                if last == ".." {
                    // `..` into an unresolved relative `..`: keep climbing on paper.
                    *path = join_path(&join_path(&head, &last), "..");
                } else {
                    *path = head;
                }
            }
            continue;
        }
        let newpath = join_path(path, &name);
        let is_link = std::fs::symlink_metadata(&newpath)
            .map(|meta| meta.file_type().is_symlink())
            .unwrap_or(false);
        if !is_link {
            *path = newpath;
            continue;
        }
        match seen.get(&newpath) {
            Some(Some(resolved)) => {
                *path = resolved.clone();
                continue;
            }
            // The symlink is not resolved yet: a loop; the tail stays as written.
            Some(None) => return (join_path(&newpath, &rest), false),
            None => {
                seen.insert(newpath.clone(), None);
            }
        }
        match std::fs::read_link(&newpath) {
            Ok(target) => {
                let target = target.to_string_lossy().into_owned();
                let (head, tail) = match target.strip_prefix('/') {
                    Some(rest) => ("/".to_string(), rest.to_string()),
                    None => (path.clone(), target),
                };
                *path = head;
                let (resolved, complete) = join_realpath(path, &tail, seen);
                if !complete {
                    return (join_path(&resolved, &rest), false);
                }
                seen.insert(newpath, Some(path.clone()));
            }
            Err(_) => {
                *path = newpath;
            }
        }
    }
    (path.clone(), true)
}

/// `os.path.split`: the part after the last `/`, and the rest (with its slash).
fn split_path(path: &str) -> (String, String) {
    match path.rfind('/') {
        Some(0) => ("/".to_string(), path[1..].to_string()),
        Some(at) => (path[..at].to_string(), path[at + 1..].to_string()),
        None => (String::new(), path.to_string()),
    }
}

/// Every simple command `command` will run, in the order written, nested ones included.
pub fn parse(command: &str, cwd: &str, variables: Option<&Bindings>) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut scope = Scope {
        cwd: cwd.to_string(),
        variables: variables.cloned().unwrap_or_default(),
        remote: String::new(),
    };
    read_str(command, &mut scope, &mut out, 0);
    out
}

// --- lexing ------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct WordTok {
    value: String,
    subs: Vec<String>,
    /// Written without any quoting; kept for parity with the Python token, whose reader also never reads it.
    #[allow(dead_code)]
    bare: bool,
}

#[derive(Debug, Clone)]
enum Token {
    Word(WordTok),
    /// A redirection; `body` holds the text of its here-document.
    Redir {
        operator: String,
        body: String,
    },
    Op(String),
    /// A stretch from here to the end of the line that no one reading can be sure of: the
    /// shells end an expansion in it at different places, so what lies after it is not one
    /// thing. Last of the tokens.
    Unread(String),
}

/// A redirection as it travels from the lexer to the reader.
struct Redirect {
    operator: String,
    body: String,
    target: Option<WordTok>,
}

fn run_end(chars: &[char], from: usize) -> usize {
    let mut end = from;
    while end < chars.len() {
        let c = chars[end];
        if matches!(
            c,
            '\\' | '\'' | '"' | '$' | '`' | '<' | '>' | '&' | '|' | ';' | '(' | ')' | '#'
        ) || c.is_whitespace()
        {
            break;
        }
        end += 1;
    }
    end
}

fn quoted_run_end(chars: &[char], from: usize) -> usize {
    let mut end = from;
    while end < chars.len() && !matches!(chars[end], '"' | '\\' | '$' | '`') {
        end += 1;
    }
    end
}

fn starts(chars: &[char], at: usize, prefix: &str) -> bool {
    prefix
        .chars()
        .enumerate()
        .all(|(step, c)| chars.get(at + step) == Some(&c))
}

fn find_from(chars: &[char], from: usize, needle: char) -> Option<usize> {
    (from..chars.len()).find(|&at| chars[at] == needle)
}

fn between(chars: &[char], start: usize, end: usize) -> String {
    let end = end.min(chars.len());
    if start >= end {
        String::new()
    } else {
        chars[start..end].iter().collect()
    }
}

/// How quotes read in a stretch of a line: as the shell reads them at large, or as text —
/// within an unquoted here-document's body, and within double quotes, where a single quote
/// is a character.
#[derive(Clone, Copy, PartialEq)]
enum Quotes {
    Shell,
    Text,
}

/// Index of the parenthesis that closes the one at `start` (`len` when it is never closed).
/// Inside, the shell's own words hold: `'…'`, `$'…'` and `"…"` (a substitution within the
/// quotes is passed over whole), a `${…}` is passed over whole, a `#` that begins a word
/// comments to the end of its line, the here-documents queued on a line are passed over, and
/// the `)` that ends a `case` pattern closes nothing.
fn closing(chars: &[char], start: usize) -> usize {
    let (mut depth, mut i, n) = (0usize, start, chars.len());
    let (mut cases, mut in_case) = (false, 0usize);
    while i < n {
        let c = chars[i];
        if c == '\\' {
            i += 2;
            continue;
        }
        if c == '\'' {
            i = find_from(chars, i + 1, '\'').map_or(n, |end| end + 1);
            continue;
        }
        if c == '$' && chars.get(i + 1) == Some(&'\'') {
            i = until(chars, i + 2, '\'') + 1;
            continue;
        }
        if c == '"' {
            i = quoted_end(chars, i);
            continue;
        }
        if c == '#'
            && i > start
            && matches!(chars[i - 1], ' ' | '\t' | '\n' | '(' | ';' | '&' | '|')
        {
            i = find_from(chars, i, '\n').unwrap_or(n);
            continue;
        }
        if starts(chars, i, "${") {
            i = brace_end(chars, i + 2, Quotes::Shell) + 1;
            continue;
        }
        if c == '<' && chars.get(i + 1) == Some(&'<') && chars.get(i + 2) != Some(&'<') {
            i = heredocs_end(chars, i);
            continue;
        }
        if c.is_alphanumeric() || c == '_' {
            let end = (i..n)
                .take_while(|at| chars[*at].is_alphanumeric() || chars[*at] == '_')
                .last()
                .unwrap_or(i)
                + 1;
            match &chars[i..end] {
                ['c', 'a', 's', 'e'] => {
                    cases = true;
                    in_case += 1;
                }
                ['e', 's', 'a', 'c'] => in_case = in_case.saturating_sub(1),
                _ => {}
            }
            i = end;
            continue;
        }
        if c == '(' {
            depth += 1;
        } else if c == ')' {
            if depth == 1 {
                if cases && in_case > 0 {
                    // `pattern)` — the commands of that branch are still to come.
                    i += 1;
                    continue;
                }
                return i;
            }
            if depth > 1 {
                depth -= 1;
            }
        }
        i += 1;
    }
    n
}

/// Index after the `"` that closes the one at `start` (`len` when it is never closed). A
/// substitution inside the quotes is passed over whole, comments within it included.
fn quoted_end(chars: &[char], start: usize) -> usize {
    let (mut i, n) = (start + 1, chars.len());
    while i < n && chars[i] != '"' {
        if chars[i] == '\\' {
            i += 2;
            continue;
        }
        if starts(chars, i, "$(") {
            i = closing(chars, i + 1) + 1;
        } else if chars[i] == '`' {
            i = until(chars, i + 1, '`') + 1;
        } else if starts(chars, i, "${") {
            i = brace_end(chars, i + 2, Quotes::Text) + 1;
        } else {
            i += 1;
        }
    }
    (i + 1).min(n)
}

/// Index of the `}` that closes the `${` whose body starts at `start` (`len` when never closed).
/// Substitutions and nested braces inside are passed over; quotes too when `quotes` is
/// [`Quotes::Shell`], and as text otherwise.
fn brace_end(chars: &[char], start: usize, quotes: Quotes) -> usize {
    let (mut depth, mut i, n) = (0usize, start, chars.len());
    while i < n {
        let c = chars[i];
        if c == '\\' {
            i += 2;
            continue;
        }
        if quotes == Quotes::Shell {
            if c == '\'' {
                i = find_from(chars, i + 1, '\'').map_or(n, |end| end + 1);
                continue;
            }
            if c == '$' && chars.get(i + 1) == Some(&'\'') {
                i = until(chars, i + 2, '\'') + 1;
                continue;
            }
            if c == '"' {
                i = quoted_end(chars, i);
                continue;
            }
        }
        if starts(chars, i, "$(") {
            i = closing(chars, i + 1) + 1;
            continue;
        }
        if c == '`' {
            i = until(chars, i + 1, '`') + 1;
            continue;
        }
        if c == '{' {
            depth += 1;
        } else if c == '}' {
            if depth == 0 {
                return i;
            }
            depth -= 1;
        }
        i += 1;
    }
    n
}

/// The here-document delimiter written at `at` (just after `<<` or `<<-`), and the index after
/// it: quotes around it and `\` within it are taken as the shell takes them, and `$'…'` as the
/// string it is.
fn delimiter(chars: &[char], at: usize) -> (Vec<char>, usize) {
    let n = chars.len();
    let mut i = at;
    let mut word = Vec::new();
    while i < n
        && !matches!(
            chars[i],
            ' ' | '\t' | '\r' | '\n' | ';' | ')' | '&' | '|' | '<' | '>'
        )
    {
        let c = chars[i];
        if c == '$' && chars.get(i + 1) == Some(&'\'') {
            // `$'…'`: the string it decodes to.
            let end = until(chars, i + 2, '\'');
            word.extend(ansi(&chars[(i + 2).min(n)..end]).chars());
            i = (end + 1).min(n);
            continue;
        }
        if c == '\\' {
            i += 1;
            if i < n {
                word.push(chars[i]);
            }
        } else if c == '\'' || c == '"' {
            // A quoted delimiter: taken literally, to the matching quote.
            let end = find_from(chars, i + 1, c).unwrap_or(n);
            word.extend(&chars[(i + 1).min(n)..end]);
            i = end;
        } else {
            word.push(c);
        }
        i += 1;
    }
    (word, i)
}

/// Index after the here-documents queued from the `<<` at `start` on: every `<<` on that line
/// is read for its delimiter, and the bodies follow in that order; past the line that ends the
/// last of them (`len` when no line does). A `#` or a `)` within a body is text.
fn heredocs_end(chars: &[char], start: usize) -> usize {
    let n = chars.len();
    let line_end = find_from(chars, start, '\n').unwrap_or(n);
    let mut words: Vec<(Vec<char>, bool)> = Vec::new();
    let mut i = start;
    while i < line_end {
        if chars[i] == '\\' {
            i += 2;
            continue;
        }
        if chars[i] == '\'' || chars[i] == '"' {
            i = find_from(chars, i + 1, chars[i]).map_or(line_end, |end| end + 1);
            continue;
        }
        if chars[i] == '<' && chars.get(i + 1) == Some(&'<') && chars.get(i + 2) != Some(&'<') {
            let dashes = chars.get(i + 2) == Some(&'-');
            let (word, after) = delimiter(chars, i + if dashes { 3 } else { 2 });
            words.push((word, dashes));
            i = after;
            continue;
        }
        i += 1;
    }
    let mut position = (line_end + 1).min(n);
    for (word, dashes) in &words {
        let mut closed = false;
        while position <= n {
            let end = find_from(chars, position, '\n').unwrap_or(n);
            let mut line = position;
            if *dashes {
                while line < end && chars[line] == '\t' {
                    line += 1;
                }
            }
            let rest = &chars[line..end];
            let rest = match rest.last() {
                Some('\r') => &rest[..rest.len() - 1],
                _ => rest,
            };
            if rest == word {
                position = if end >= n { n } else { end + 1 };
                closed = true;
                break;
            }
            if end >= n {
                break;
            }
            position = end + 1;
        }
        if !closed {
            return n;
        }
    }
    position
}

/// What runs inside `$((…))`. Arithmetic as a rule — the shell reads it so when the text
/// closes with `))` — and otherwise a substitution of a subshell, which the shell reads it as
/// when it is no arithmetic: `(cmd) )`, or a command and a `;` within.
fn arithmetic(chars: &[char], from: usize, to: usize, quotes: Quotes, depth: usize) -> Vec<String> {
    if from >= to || to > chars.len() {
        return Vec::new();
    }
    if chars.get(to.wrapping_sub(1)) == Some(&')') {
        subs_in(&chars[from..to], quotes, depth)
    } else {
        vec![format!("({})", between(chars, from, to))]
    }
}

/// The commands that run inside a stretch of a line, read with these `quotes`: every `$(…)`,
/// `` `…` `` and expansion within it, as text. Deeper than the reader goes, the stretch is
/// kept whole as one of them, to be read no further there.
fn subs_in(chars: &[char], quotes: Quotes, depth: usize) -> Vec<String> {
    if chars.is_empty() {
        return Vec::new();
    }
    if depth > MAX_DEPTH {
        return vec![chars.iter().collect()];
    }
    let mut found = Vec::new();
    let (mut i, n) = (0, chars.len());
    while i < n {
        let c = chars[i];
        if c == '\\' {
            i += 2;
            continue;
        }
        match quotes {
            Quotes::Shell if c == '\'' => {
                i = find_from(chars, i + 1, '\'').map_or(n, |end| end + 1);
                continue;
            }
            Quotes::Shell if c == '$' && chars.get(i + 1) == Some(&'\'') => {
                i = until(chars, i + 2, '\'') + 1;
                continue;
            }
            Quotes::Shell if c == '"' => {
                let end = quoted_end(chars, i);
                let inner =
                    &chars[(i + 1).min(end.saturating_sub(1))..end.saturating_sub(1).max(i + 1)];
                found.extend(subs_in(inner, Quotes::Text, depth + 1));
                i = end;
                continue;
            }
            _ => {}
        }
        if starts(chars, i, "$((") {
            let end = closing(chars, i + 1);
            found.extend(arithmetic(chars, i + 3, end, Quotes::Text, depth + 1));
            i = end + 1;
        } else if starts(chars, i, "$(") {
            let end = closing(chars, i + 1);
            found.push(between(chars, i + 2, end));
            i = end + 1;
        } else if c == '`' {
            let end = until(chars, i + 1, '`');
            found.push(between(chars, i + 1, end).replace("\\`", "`"));
            i = end + 1;
        } else if starts(chars, i, "${") {
            let end = brace_end(chars, i + 2, quotes);
            let inner = &chars[(i + 2).min(end)..end];
            found.extend(subs_in(inner, quotes, depth + 1));
            i = end + 1;
        } else {
            i += 1;
        }
    }
    found
}

/// What runs inside the body of a here-document whose delimiter is not quoted: there the
/// shell expands and nothing else, so quotes are text and `\` escapes.
fn body_subs(chars: &[char]) -> Vec<String> {
    subs_in(chars, Quotes::Text, 0)
}

/// Why the reader goes no further into a stretch of a line besides its depth: its program is
/// named by something the line does not say, or the shells end an expansion in it at
/// different places.
pub const NAMED: &str = "with its program not written as a name";
pub const DESYNCHRONIZED: &str = "where shells read it differently";

/// The segment that keeps a stretch the reader goes no further into: what is written there
/// is not read as commands, and nothing may read the line as if it held only what lies outside.
pub(crate) fn opaque(text: &str, scope: &Scope, why: &str) -> Segment {
    Segment::new(
        vec![text.to_string()],
        "",
        &Bindings::new(),
        Vec::new(),
        String::new(),
        Vec::new(),
        scope,
        &[why.to_string()],
    )
}

/// A backtick substitution within double quotes, as the shell reads it: one `\` comes off
/// `` ` ``, `$`, `"` and `\`.
fn unquote(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\'
            && matches!(
                chars.get(i + 1),
                Some('`') | Some('$') | Some('"') | Some('\\')
            )
        {
            i += 1;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Index of the next unescaped `stop` character (`len` when there is none).
fn until(chars: &[char], start: usize, stop: char) -> usize {
    let (mut i, n) = (start, chars.len());
    while i < n {
        if chars[i] == '\\' {
            i += 2;
            continue;
        }
        if chars[i] == stop {
            return i;
        }
        i += 1;
    }
    n
}

/// `$'…'` escapes as the shell decodes them: `\n`, `\t`, `\r`, `\a`, `\b`, `\e`, `\f`, `\v`,
/// `\\`, `\'`, `\"`, `\xHH`, `\uHHHH`, `\UHHHHHHHH`, an octal `\NNN` and `\cX`; anything else
/// keeps its backslash.
fn ansi(text: &[char]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < text.len() {
        if text[i] != '\\' {
            out.push(text[i]);
            i += 1;
            continue;
        }
        let Some(&next) = text.get(i + 1) else {
            out.push('\\');
            break;
        };
        let simple = match next {
            'n' => Some('\n'),
            't' => Some('\t'),
            'r' => Some('\r'),
            'a' => Some('\u{7}'),
            'b' => Some('\u{8}'),
            'e' | 'E' => Some('\u{1b}'),
            'f' => Some('\u{c}'),
            'v' => Some('\u{b}'),
            '\\' | '\'' | '"' => Some(next),
            _ => None,
        };
        let (pushed, width) = if let Some(c) = simple {
            (Some(c), 2)
        } else if matches!(next, 'x' | 'u' | 'U') {
            let digits = match next {
                'x' => 2,
                'u' => 4,
                _ => 8,
            };
            let end = (i + 2..(i + 2 + digits).min(text.len()))
                .take_while(|at| text[*at].is_ascii_hexdigit())
                .last()
                .map_or(i + 2, |at| at + 1);
            let value = u32::from_str_radix(&text[i + 2..end].iter().collect::<String>(), 16).ok();
            (value.and_then(char::from_u32), end - i)
        } else if next.is_ascii_digit() && next <= '7' {
            let end = (i + 1..(i + 4).min(text.len()))
                .take_while(|at| ('0'..='7').contains(&text[*at]))
                .last()
                .map_or(i + 2, |at| at + 1);
            let value = u32::from_str_radix(&text[i + 1..end].iter().collect::<String>(), 8).ok();
            (value.and_then(char::from_u32), end - i)
        } else if next == 'c' {
            // `\cX`: the control character of X; `\c?` is delete.
            let control = text.get(i + 2).copied().map(|c| {
                if c == '?' {
                    '\u{7f}'
                } else {
                    char::from_u32((c as u32) & 0x1f).unwrap_or(c)
                }
            });
            (control, if control.is_some() { 3 } else { 2 })
        } else {
            (None, 0)
        };
        match pushed {
            Some(c) => out.push(c),
            None => {
                out.push('\\');
                out.push(next);
            }
        }
        i += if width == 0 { 2 } else { width };
    }
    out
}

const REDIRECTS: [&str; 12] = [
    "<<<", "<<-", "<<", "<>", "<&", "<", "&>>", "&>", ">>", ">&", ">|", ">",
];

fn lex(text: &[char]) -> Vec<Token> {
    lex_with(text, true)
}

/// [`lex`]; with `comments` off, a `#` is a character of a word (inside an expansion).
fn lex_with(text: &[char], comments: bool) -> Vec<Token> {
    let mut tokens: Vec<Token> = Vec::new();
    let mut parts: Vec<char> = Vec::new();
    let mut subs: Vec<String> = Vec::new();
    let (mut opened, mut bare) = (false, true);
    // Indexes of `<<` tokens whose bodies start after the next line break.
    let mut heredocs: Vec<usize> = Vec::new();
    let (mut i, n) = (0usize, text.len());

    fn flush(
        tokens: &mut Vec<Token>,
        parts: &mut Vec<char>,
        subs: &mut Vec<String>,
        opened: &mut bool,
        bare: &mut bool,
    ) {
        if *opened {
            tokens.push(Token::Word(WordTok {
                value: parts.iter().collect(),
                subs: std::mem::take(subs),
                bare: *bare,
            }));
            parts.clear();
            *opened = false;
            *bare = true;
        }
    }

    while i < n {
        let run = run_end(text, i);
        if run > i {
            parts.extend(&text[i..run]);
            opened = true;
            i = run;
            continue;
        }
        let c = text[i];
        if c == '\\' {
            if i + 1 >= n {
                i += 1;
            } else if text[i + 1] == '\n' {
                i += 2; // a continued line
            } else {
                parts.push(text[i + 1]);
                (opened, bare) = (true, false);
                i += 2;
            }
        } else if c == '\'' {
            let end = find_from(text, i + 1, '\'').unwrap_or(n);
            parts.extend(between(text, i + 1, end).chars());
            (opened, bare) = (true, false);
            i = end + 1;
        } else if c == '"' {
            i += 1;
            while i < n && text[i] != '"' {
                let run = quoted_run_end(text, i);
                if run > i {
                    parts.extend(&text[i..run]);
                    i = run;
                } else if text[i] == '\\' {
                    let following = text.get(i + 1).copied();
                    if following != Some('\n') {
                        match following {
                            Some(c) if matches!(c, '$' | '`' | '"' | '\\') => parts.push(c),
                            Some(c) => {
                                parts.push('\\');
                                parts.push(c);
                            }
                            None => parts.push('\\'),
                        }
                    }
                    i += 2;
                } else if starts(text, i, "$((") {
                    let end = closing(text, i + 1);
                    subs.extend(arithmetic(text, i + 3, end, Quotes::Text, 0));
                    parts.extend(between(text, i, end + 1).chars());
                    i = end + 1;
                } else if starts(text, i, "$(") {
                    let end = closing(text, i + 1);
                    subs.push(between(text, i + 2, end));
                    parts.extend(between(text, i, end + 1).chars());
                    i = end + 1;
                } else if starts(text, i, "${") {
                    // Within double quotes a single quote in the expansion is a character to
                    // zsh and opens a string in bash, so the two end the expansion at different
                    // places. Where they part ways nothing after it is one thing.
                    let plain = brace_end(text, i + 2, Quotes::Text);
                    if plain != brace_end(text, i + 2, Quotes::Shell) {
                        flush(&mut tokens, &mut parts, &mut subs, &mut opened, &mut bare);
                        tokens.push(Token::Unread(between(text, i, n)));
                        return tokens;
                    }
                    let end = plain.min(n.saturating_sub(1)).max(i + 2);
                    subs.extend(subs_in(&text[i + 2..end], Quotes::Text, 0));
                    parts.extend(between(text, i, end + 1).chars());
                    i = end + 1;
                } else if text[i] == '`' {
                    let end = until(text, i + 1, '`');
                    // Within the quotes the shell takes one `\` off `` ` ``, `$`, `"` and `\`.
                    subs.push(unquote(&between(text, i + 1, end)));
                    parts.extend(between(text, i, end + 1).chars());
                    i = end + 1;
                } else {
                    parts.push(text[i]);
                    i += 1;
                }
            }
            (opened, bare) = (true, false);
            i += 1;
        } else if c == '$' {
            if starts(text, i, "$'") {
                let end = until(text, i + 2, '\'');
                let raw = between(text, i + 2, end);
                let raw: Vec<char> = raw.chars().collect();
                parts.extend(ansi(&raw).chars());
                (opened, bare) = (true, false);
                i = end + 1;
            } else if starts(text, i, "$((") {
                let end = closing(text, i + 1);
                // What runs inside an arithmetic expansion runs.
                subs.extend(arithmetic(text, i + 3, end, Quotes::Text, 0));
                parts.extend(between(text, i, end + 1).chars());
                opened = true;
                i = end + 1;
            } else if starts(text, i, "$(") {
                let end = closing(text, i + 1);
                subs.push(between(text, i + 2, end));
                parts.extend(between(text, i, end + 1).chars());
                opened = true;
                i = end + 1;
            } else if starts(text, i, "${") {
                let end = brace_end(text, i + 2, Quotes::Shell)
                    .min(n.saturating_sub(1))
                    .max(i + 2);
                // And inside a parameter expansion.
                subs.extend(subs_in(&text[i + 2..end], Quotes::Shell, 0));
                parts.extend(between(text, i, end + 1).chars());
                opened = true;
                i = end + 1;
            } else {
                parts.push('$');
                opened = true;
                i += 1;
            }
        } else if c == '`' {
            let end = until(text, i + 1, '`');
            subs.push(between(text, i + 1, end).replace("\\`", "`"));
            parts.extend(between(text, i, end + 1).chars());
            opened = true;
            i = end + 1;
        } else if (c == '<' || c == '>') && text.get(i + 1) == Some(&'(') {
            let end = closing(text, i + 1); // process substitution
            subs.push(between(text, i + 2, end));
            parts.extend(between(text, i, end + 1).chars());
            opened = true;
            i = end + 1;
        } else if c == ' ' || c == '\t' || c == '\r' {
            flush(&mut tokens, &mut parts, &mut subs, &mut opened, &mut bare);
            i += 1;
        } else if c == '\n' {
            flush(&mut tokens, &mut parts, &mut subs, &mut opened, &mut bare);
            tokens.push(Token::Op(";".to_string()));
            i += 1;
            for index in std::mem::take(&mut heredocs) {
                i = heredoc(text, i, &mut tokens, index);
            }
        } else if c == '#' {
            if opened || !comments {
                parts.push(c);
                i += 1;
            } else {
                i = find_from(text, i, '\n').unwrap_or(n);
            }
        } else if c == '<' || c == '>' || (c == '&' && starts(text, i, "&>")) {
            if opened
                && bare
                && !starts(text, i, "&>")
                && !parts.is_empty()
                && parts.iter().all(|c| c.is_ascii_digit())
            {
                parts.clear(); // a file descriptor number: part of the redirection, not a word
                opened = false;
            } else {
                flush(&mut tokens, &mut parts, &mut subs, &mut opened, &mut bare);
            }
            let operator = REDIRECTS
                .iter()
                .find(|candidate| starts(text, i, candidate))
                .expect("a redirect operator");
            if *operator == "<<" || *operator == "<<-" {
                heredocs.push(tokens.len());
            }
            tokens.push(Token::Redir {
                operator: operator.to_string(),
                body: String::new(),
            });
            i += operator.chars().count();
        } else if c == '&' {
            flush(&mut tokens, &mut parts, &mut subs, &mut opened, &mut bare);
            let double = starts(text, i, "&&");
            tokens.push(Token::Op(if double { "&&" } else { "&" }.to_string()));
            i += if double { 2 } else { 1 };
        } else if c == '|' {
            flush(&mut tokens, &mut parts, &mut subs, &mut opened, &mut bare);
            if starts(text, i, "||") {
                tokens.push(Token::Op("||".to_string()));
                i += 2;
            } else {
                tokens.push(Token::Op("|".to_string()));
                i += if starts(text, i, "|&") { 2 } else { 1 };
            }
        } else if c == ';' {
            flush(&mut tokens, &mut parts, &mut subs, &mut opened, &mut bare);
            tokens.push(Token::Op(";".to_string()));
            i += if starts(text, i, ";;") { 2 } else { 1 };
        } else {
            // ( or )
            flush(&mut tokens, &mut parts, &mut subs, &mut opened, &mut bare);
            tokens.push(Token::Op(c.to_string()));
            i += 1;
        }
    }
    flush(&mut tokens, &mut parts, &mut subs, &mut opened, &mut bare);
    tokens
}

/// Read the body of the here-document whose `<<` is `tokens[index]`; returns where reading goes on.
fn heredoc(text: &[char], start: usize, tokens: &mut [Token], index: usize) -> usize {
    let strip = match &tokens[index] {
        Token::Redir { operator, .. } => operator == "<<-",
        _ => false,
    };
    let delimiter = match tokens.get(index + 1) {
        Some(Token::Word(word)) => word.value.clone(),
        _ => String::new(),
    };
    let (mut position, n) = (start, text.len());
    while position <= n {
        let end = find_from(text, position, '\n').unwrap_or(n);
        let line = between(text, position, end);
        let line = if strip {
            line.trim_start_matches('\t')
        } else {
            line.as_str()
        };
        // A line that ends in `\r\n` ends the document for the shell too.
        if line.trim_end_matches('\r') == delimiter {
            if let Token::Redir { body, .. } = &mut tokens[index] {
                *body = between(text, start, position);
            }
            return if end >= n { n } else { end + 1 };
        }
        if end >= n {
            break;
        }
        position = end + 1;
    }
    if let Token::Redir { body, .. } = &mut tokens[index] {
        *body = between(text, start, n);
    }
    n
}

// --- reading ------------------------------------------------------------------------------------

struct Scope {
    cwd: String,
    variables: Bindings,
    remote: String,
}

impl Scope {
    fn child(&self, remote: Option<&str>) -> Scope {
        match remote {
            // Another machine: its directories are not ours.
            Some(host) => Scope {
                cwd: String::new(),
                variables: self.variables.clone(),
                remote: host.to_string(),
            },
            None => Scope {
                cwd: self.cwd.clone(),
                variables: self.variables.clone(),
                remote: self.remote.clone(),
            },
        }
    }
}

fn read_str(text: &str, scope: &mut Scope, out: &mut Vec<Segment>, depth: usize) {
    let chars: Vec<char> = text.chars().collect();
    read(&chars, scope, out, depth);
}

fn read(text: &[char], scope: &mut Scope, out: &mut Vec<Segment>, depth: usize) {
    let tokens = lex(text);
    let mut words: Vec<WordTok> = Vec::new();
    let mut redirects: Vec<Redirect> = Vec::new();
    let (mut piped, mut previous) = (false, Vec::<Segment>::new());
    let mut pending: Option<usize> = None; // a redirection waiting for its target word
    let mut saved: Vec<String> = Vec::new();
    // Whether each block open at this point (`(…)`, `if … fi`, `while … done`, …) stands in a
    // pipeline: what comes into the block comes into each command in it.
    let mut blocks: Vec<bool> = Vec::new();

    fn finish(
        words: &mut Vec<WordTok>,
        redirects: &mut Vec<Redirect>,
        piped: &mut bool,
        previous: &mut Vec<Segment>,
        next_piped: bool,
        scope: &mut Scope,
        out: &mut Vec<Segment>,
        depth: usize,
    ) {
        if !words.is_empty() || !redirects.is_empty() {
            let (feed, files) = if *piped {
                produced(previous)
            } else {
                (String::new(), Vec::new())
            };
            let made = simple(
                std::mem::take(words),
                std::mem::take(redirects),
                scope,
                out,
                depth,
                &feed,
                &files,
            );
            // What a block hands on is what its last command that writes produced: a word that
            // only closes the block, or one of the shell's own that writes nothing, is passed over.
            if made.iter().any(|segment| !QUIET.contains(&segment.name())) {
                *previous = made;
            }
        } else if !next_piped {
            previous.clear();
        }
        *piped = next_piped;
    }

    for token in tokens {
        match token {
            Token::Word(word) => {
                if let Some(index) = pending {
                    redirects[index].target = Some(word);
                    pending = None;
                } else {
                    if words.is_empty() {
                        match word.value.as_str() {
                            "if" | "while" | "until" | "for" | "case" | "select" => {
                                blocks.push(piped);
                            }
                            "fi" | "done" | "esac" => {
                                blocks.pop();
                            }
                            _ => {}
                        }
                    }
                    words.push(word);
                }
            }
            Token::Redir { operator, body } => {
                pending = Some(redirects.len());
                redirects.push(Redirect {
                    operator,
                    body,
                    target: None,
                });
            }
            Token::Unread(text) => {
                // What follows is not read as commands: the line is refused as a whole.
                out.push(opaque(&text, scope, DESYNCHRONIZED));
                return;
            }
            Token::Op(operator) => {
                pending = None;
                // A subshell stands in the pipeline it is written in: what came before still
                // feeds it, and what it ends with still feeds what comes after.
                let subshell = matches!(operator.as_str(), "(" | ")");
                let kept = subshell.then(|| previous.clone());
                let in_block = blocks.last() == Some(&true) && !subshell;
                let next_piped = operator == "|" || in_block || (subshell && piped);
                let block_piped = piped;
                finish(
                    &mut words,
                    &mut redirects,
                    &mut piped,
                    &mut previous,
                    next_piped,
                    scope,
                    out,
                    depth,
                );
                if let Some(kept) = kept {
                    if previous.is_empty() {
                        *&mut previous = kept;
                    }
                    if operator == "(" {
                        blocks.push(block_piped);
                    } else {
                        blocks.pop();
                    }
                }
                if operator == "(" {
                    saved.push(scope.cwd.clone());
                } else if operator == ")" {
                    if let Some(cwd) = saved.pop() {
                        scope.cwd = cwd;
                    }
                }
            }
        }
    }
    finish(
        &mut words,
        &mut redirects,
        &mut piped,
        &mut previous,
        false,
        scope,
        out,
        depth,
    );
}

/// Words of the shell that write nothing to a pipe.
const QUIET: [&str; 24] = [
    ":", "true", "false", "break", "continue", "cd", "pushd", "popd", "export", "set", "unset",
    "shift", "readonly", "declare", "typeset", "local", "umask", "alias", "unalias", "shopt",
    "exit", "return", "wait", "times",
];

/// What the command before a pipe writes into it, as far as the line shows: (text, files).
fn produced(previous: &[Segment]) -> (String, Vec<String>) {
    let Some(segment) = previous.last() else {
        return (String::new(), Vec::new());
    };
    match segment.name() {
        "echo" | "printf" => (segment.args().join(" "), Vec::new()),
        "cat" => {
            if !segment.stdin.is_empty() {
                (segment.stdin.clone(), Vec::new())
            } else {
                (
                    String::new(),
                    segment
                        .args()
                        .iter()
                        .filter(|word| !word.starts_with('-'))
                        .cloned()
                        .collect(),
                )
            }
        }
        _ => (String::new(), Vec::new()),
    }
}

/// `NAME=value` split the way the reader sees an assignment; anything else is not one.
fn assign_split(word: &str) -> Option<(&str, &str)> {
    let bytes = word.as_bytes();
    let first = *bytes.first()?;
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return None;
    }
    for (position, &byte) in bytes.iter().enumerate() {
        if byte == b'=' {
            return Some((&word[..position], &word[position + 1..]));
        }
        if !(byte.is_ascii_alphanumeric() || byte == b'_') {
            return None;
        }
    }
    None
}

/// One simple command as written -> the segments it stands for (nested commands first).
fn simple(
    words: Vec<WordTok>,
    redirects: Vec<Redirect>,
    scope: &mut Scope,
    out: &mut Vec<Segment>,
    depth: usize,
    feed: &str,
    files: &[String],
) -> Vec<Segment> {
    let mut nested: Vec<String> = words
        .iter()
        .flat_map(|word| word.subs.iter().cloned())
        .collect();
    nested.extend(
        redirects
            .iter()
            .filter_map(|redirect| redirect.target.as_ref())
            .flat_map(|word| word.subs.iter().cloned()),
    );
    for redirect in redirects
        .iter()
        .filter(|redirect| matches!(redirect.operator.as_str(), "<<" | "<<-"))
    {
        // A here-document whose delimiter is not quoted is expanded by the shell: what runs
        // inside its body runs.
        if let Some(body) = redirect
            .target
            .as_ref()
            .filter(|word| word.bare)
            .map(|_| redirect.body.as_str())
            .filter(|body| !body.is_empty())
        {
            nested.extend(body_subs(&body.chars().collect::<Vec<_>>()));
        }
    }
    if depth < MAX_DEPTH {
        for sub in &nested {
            read_str(sub, &mut scope.child(None), out, depth + 1);
        }
    } else {
        // Deeper than the reader goes: what is written there is kept as it stands, so that
        // nothing reads the line as if it held only what lies outside.
        for sub in &nested {
            out.push(opaque(
                sub,
                scope,
                &format!("more than {MAX_DEPTH} commands deep"),
            ));
        }
    }
    let mut env = Bindings::new();
    let mut index = 0;
    while index < words.len() {
        match assign_split(&words[index].value) {
            Some((name, value)) => {
                bind(&mut env, name, expand(value, Some(&scope.variables)));
                index += 1;
            }
            None => break,
        }
    }
    let values: Vec<String> = words[index..]
        .iter()
        .map(|word| word.value.clone())
        .collect();
    let mut stdin = feed.to_string();
    let mut inputs = files.to_vec();
    let mut targets: Vec<(String, String)> = Vec::new();
    for redirect in &redirects {
        let target = redirect
            .target
            .as_ref()
            .map(|word| word.value.clone())
            .unwrap_or_default();
        if redirect.operator == "<<" || redirect.operator == "<<-" {
            stdin.push_str(&redirect.body);
        } else if redirect.operator == "<<<" {
            stdin.push_str(&target);
        } else if redirect.operator == "<" {
            inputs.push(target.clone());
        }
        targets.push((redirect.operator.clone(), target));
    }
    if values.is_empty() {
        // NAME=value on its own holds for the commands after it.
        for (name, value) in &env {
            scope.variables.insert(name.clone(), value.clone());
        }
        if !targets.is_empty() {
            let segment = Segment::new(Vec::new(), "", &env, targets, stdin, inputs, scope, &[]);
            out.push(segment.clone());
            return vec![segment];
        }
        return Vec::new();
    }
    command(values, env, targets, stdin, inputs, scope, out, depth)
}

/// ``values`` after a wrapper's own options (and ``positionals`` leading words): the command it runs.
fn options_end(
    values: &[String],
    valued: &str,
    positionals: usize,
    env: Option<&mut Bindings>,
) -> Vec<String> {
    let (mut index, n) = (0usize, values.len());
    let mut env = env;
    while index < n {
        let word = &values[index];
        if word == "--" {
            index += 1;
            break;
        }
        if let Some(bindings) = env.as_deref_mut() {
            if let Some((name, value)) = assign_split(word) {
                bindings.insert(name.to_string(), Value::from(value.to_string()));
                index += 1;
                continue;
            }
        }
        if !word.starts_with('-') || word == "-" {
            break;
        }
        if word.starts_with("--") {
            index += if !word.contains('=') && LONG_VALUED.contains(&word.as_str()) {
                2
            } else {
                1
            };
            continue;
        }
        let letters: Vec<char> = word.chars().collect();
        if letters.len() == 2 {
            index += if valued.contains(letters[1]) { 2 } else { 1 };
        } else {
            // bundled: `-uroot` carries its value, `-Hu root` takes the next word
            index += if !valued.contains(letters[1])
                && valued.contains(*letters.last().expect("non-empty word"))
            {
                2
            } else {
                1
            };
        }
    }
    let at = (index + positionals).min(values.len());
    values[at..].to_vec()
}

const SHELLS: [&str; 7] = ["bash", "sh", "zsh", "dash", "ksh", "ash", "fish"];
const SKIP_WORDS: [&str; 9] = [
    "if", "then", "else", "elif", "while", "until", "do", "!", "{",
];
const DROP_WORDS: [&str; 9] = [
    "for", "select", "case", "function", "fi", "done", "esac", "}", "in",
];

/// Programs that run another program: (short options that take a value, words to skip before the command).
const WRAPPERS: [(&str, &str, usize); 25] = [
    ("sudo", "ugCDhprtTU", 0),
    ("doas", "uC", 0),
    ("command", "", 0),
    ("builtin", "", 0),
    ("exec", "a", 0),
    ("time", "fo", 0),
    ("nohup", "", 0),
    ("nice", "n", 0),
    ("ionice", "cnp", 0),
    ("stdbuf", "ioe", 0),
    ("setsid", "", 0),
    ("timeout", "sk", 1),
    ("gtimeout", "sk", 1),
    ("caffeinate", "tw", 0),
    ("unbuffer", "", 0),
    ("chronic", "", 0),
    ("taskset", "", 1),
    ("env", "uCS", 0),
    ("xargs", "EIiLlnPsda", 0),
    ("npx", "pc", 0),
    ("pnpx", "pc", 0),
    ("bunx", "", 0),
    ("uvx", "", 0),
    ("noglob", "", 0),
    ("nocorrect", "", 0),
];
const LONG_VALUED: [&str; 15] = [
    "--user",
    "--group",
    "--signal",
    "--kill-after",
    "--package",
    "--chdir",
    "--unset",
    "--max-args",
    "--max-procs",
    "--delimiter",
    "--replace",
    "--with",
    "--from",
    "--python",
    "--env-file",
];
/// `<runner> <verb> [options] [--] command ...`
const RUNNERS: [(&str, &str); 20] = [
    ("pnpm", "exec"),
    ("pnpm", "dlx"),
    ("yarn", "dlx"),
    ("yarn", "exec"),
    ("uv", "run"),
    ("poetry", "run"),
    ("pipenv", "run"),
    ("pipx", "run"),
    ("bundle", "exec"),
    ("mise", "exec"),
    ("mise", "x"),
    ("op", "run"),
    ("doppler", "run"),
    ("dotenv", "run"),
    ("hatch", "run"),
    ("pdm", "run"),
    ("rye", "run"),
    ("conda", "run"),
    ("aws-vault", "exec"),
    ("direnv", "exec"),
];
const SSH_VALUED: &str = "bcDEeFIiJLlmOopQRSWw";
/// Programs that take a command line as the value of an option.
const SCRIPT_FLAGS: [(&str, &[&str]); 5] = [
    ("su", &["-c", "--command"]),
    ("runuser", &["-c", "--command"]),
    ("script", &["-c"]),
    ("flock", &["-c"]),
    ("nix-shell", &["--run", "--command"]),
];

#[allow(clippy::too_many_arguments)]
fn command(
    mut values: Vec<String>,
    mut env: Bindings,
    redirects: Vec<(String, String)>,
    stdin: String,
    inputs: Vec<String>,
    scope: &mut Scope,
    out: &mut Vec<Segment>,
    depth: usize,
) -> Vec<Segment> {
    let mut made: Vec<Segment> = Vec::new();

    #[allow(clippy::too_many_arguments)]
    fn emit(
        words: Vec<String>,
        program: &str,
        env: &Bindings,
        redirects: &[(String, String)],
        stdin: &str,
        inputs: &[String],
        scope: &Scope,
        through: &[String],
        out: &mut Vec<Segment>,
        made: &mut Vec<Segment>,
    ) -> Segment {
        let segment = Segment::new(
            words,
            program,
            env,
            redirects.to_vec(),
            stdin.to_string(),
            inputs.to_vec(),
            scope,
            through,
        );
        out.push(segment.clone());
        made.push(segment.clone());
        segment
    }

    fn nested(
        text: &str,
        remote: Option<&str>,
        scope: &Scope,
        out: &mut Vec<Segment>,
        depth: usize,
    ) {
        if text.trim().is_empty() {
            return;
        }
        if depth < MAX_DEPTH {
            read_str(text, &mut scope.child(remote), out, depth + 1);
        } else {
            out.push(opaque(
                text,
                scope,
                &format!("more than {MAX_DEPTH} commands deep"),
            ));
        }
    }

    let quoted_join = |words: &[String]| {
        words
            .iter()
            .map(|word| quote(word))
            .collect::<Vec<_>>()
            .join(" ")
    };

    // What the command still to be read was written behind, oldest first.
    let mut through: Vec<String> = Vec::new();
    while !values.is_empty() {
        while !values.is_empty() && SKIP_WORDS.contains(&values[0].as_str()) {
            values.remove(0);
        }
        if values.is_empty() || DROP_WORDS.contains(&values[0].as_str()) {
            // A word that closes a block still carries what was redirected onto it: `{ gh …; }
            // > file` writes the file, and `} <<EOF` reads the body. It is a segment of its own,
            // not nothing.
            // Not part of what the block hands on: a pipe after it still carries what the
            // block's own command produced.
            if !values.is_empty()
                && (!redirects.is_empty() || !stdin.is_empty() || !inputs.is_empty())
            {
                out.push(Segment::new(
                    values.clone(),
                    &values[0],
                    &env,
                    redirects.clone(),
                    stdin.clone(),
                    inputs.clone(),
                    scope,
                    &[],
                ));
            }
            return made;
        }
        // A program named by an expansion is written out when the line itself set the variable.
        // Otherwise the line does not say which program it is: not `gh` because `gh` follows a
        // variable that may be empty, and not any program when the variable names one.
        if values[0].contains(['$', '`']) {
            let written = expand(&values[0], Some(&scope.variables));
            if written.contains(['$', '`']) {
                out.push(opaque(&values.join(" "), scope, NAMED));
                return made;
            }
            let pieces: Vec<String> = written.split_whitespace().map(str::to_string).collect();
            values.splice(0..1, pieces);
            continue;
        }
        let program = values[0].clone();
        let base = basename(&program);
        let name = if base.is_empty() {
            program.clone()
        } else {
            base.to_string()
        };
        let rest: Vec<String> = values[1..].to_vec();

        let wrapper = WRAPPERS
            .iter()
            .find(|(known, _, _)| *known == name.as_str());
        if let Some((_, valued, positionals)) = wrapper {
            through.push(name.clone());
            // `env -S 'a b c'`: the string is the command line. Written `-S`, bundled with
            // other short options (`-iS`), or as `--split-string` — wherever among the options.
            let split = if name == "env" {
                rest.iter().enumerate().find_map(|(at, word)| {
                    let attached = |from: usize| word.get(from..).filter(|tail| !tail.is_empty());
                    match word.as_str() {
                        "-S" | "--split-string" => {
                            rest.get(at + 1).map(|split| (split.clone(), at + 2))
                        }
                        other if other.starts_with("--split-string=") => {
                            attached("--split-string=".len())
                                .map(|split| (split.to_string(), at + 1))
                        }
                        other if other.starts_with('-') && !other.starts_with("--") => other[1..]
                            .find('S')
                            .and_then(|k| match attached(1 + k + 1) {
                                // `-S'…'` carries it in the word; `-iS '…'` takes the word after.
                                Some(tail) => Some((tail.to_string(), at + 1)),
                                None => rest.get(at + 1).map(|split| (split.clone(), at + 2)),
                            }),
                        _ => None,
                    }
                })
            } else {
                None
            };
            if let Some((split, after)) = split.filter(|(split, _)| !split.is_empty()) {
                emit(
                    with_name(&name, &rest),
                    &program,
                    &env,
                    &redirects,
                    &stdin,
                    &inputs,
                    scope,
                    &through,
                    out,
                    &mut made,
                );
                let mut line = vec![split];
                line.extend(rest[after..].iter().cloned());
                nested(&line.join(" "), None, scope, out, depth);
                return made;
            }
            let inner = if name == "env" {
                options_end(&rest, valued, *positionals, Some(&mut env))
            } else {
                options_end(&rest, valued, *positionals, None)
            };
            if inner.is_empty() {
                emit(
                    with_name(&name, &rest),
                    &program,
                    &env,
                    &redirects,
                    &stdin,
                    &inputs,
                    scope,
                    &through,
                    out,
                    &mut made,
                );
                return made;
            }
            values = inner;
            continue;
        }
        if name == "harness" {
            // `harness prove -- command` and the like run the command, and are themselves an act of harness's.
            let runs = rest.iter().position(|word| word == "--").filter(|at| {
                let words: Vec<&str> = rest[..*at].iter().map(String::as_str).collect();
                words.contains(&"prove")
                    || words
                        .windows(2)
                        .any(|two| matches!(two, ["secret" | "resource" | "queue", "run"]))
            });
            if let Some(at) = runs.filter(|at| at + 1 < rest.len()) {
                through.push(name.clone());
                emit(
                    values.clone(),
                    &program,
                    &env,
                    &redirects,
                    &stdin,
                    &inputs,
                    scope,
                    &through,
                    out,
                    &mut made,
                );
                values = rest[at + 1..].to_vec();
                continue;
            }
        }
        if values.len() > 2 && RUNNERS.contains(&(name.as_str(), values[1].as_str())) {
            through.push(format!("{name} {}", values[1]));
            let mut inner = values[2..].to_vec();
            inner = match inner.iter().position(|word| word == "--") {
                Some(at) => inner[at + 1..].to_vec(),
                None => options_end(&inner, "", 0, None),
            };
            if (name == "aws-vault" || name == "direnv")
                && !values.iter().any(|word| word == "--")
                && !inner.is_empty()
            {
                inner = inner[1..].to_vec(); // the profile or directory comes first
            }
            if !inner.is_empty() {
                values = inner;
                continue;
            }
        }
        if is_python(&name) && rest.iter().any(|word| word == "-m") {
            let at = rest
                .iter()
                .position(|word| word == "-m")
                .expect("checked above");
            if !rest[..at].iter().any(|word| word == "-c") {
                // `python -m twine upload` is `twine upload`
                through.push(format!("{name} -m"));
                let next = rest[at + 1..].to_vec();
                if !next.is_empty() {
                    values = next;
                    continue;
                }
                return made;
            }
        }

        emit(
            with_name(&name, &rest),
            &program,
            &env,
            &redirects,
            &stdin,
            &inputs,
            scope,
            &through,
            out,
            &mut made,
        );
        let script_flag_program = SCRIPT_FLAGS
            .iter()
            .find(|(known, _)| *known == name.as_str());
        if SHELLS.contains(&name.as_str()) {
            let script = shell_script(&rest);
            if !script.is_empty() {
                nested(&script, None, scope, out, depth);
            } else if !stdin.is_empty() && !rest.iter().any(|word| !word.starts_with('-')) {
                nested(&stdin, None, scope, out, depth); // `bash <<EOF` and `echo '...' | sh`: the input is the script
            }
        } else if let Some((_, flags)) = script_flag_program {
            for flag in *flags {
                if rest[..rest.len().saturating_sub(1)]
                    .iter()
                    .any(|word| word == flag)
                {
                    let at = rest
                        .iter()
                        .position(|word| word == flag)
                        .expect("checked above");
                    nested(&rest[at + 1], None, scope, out, depth);
                }
            }
        } else if name == "eval" {
            nested(&rest.join(" "), None, scope, out, depth);
        } else if name == "ssh" {
            let (host, remote_command) = ssh_parts(&rest);
            if !host.is_empty() {
                if !remote_command.is_empty() {
                    nested(&remote_command, Some(&host), scope, out, depth);
                } else if !stdin.is_empty() {
                    nested(&stdin, Some(&host), scope, out, depth);
                }
            }
        } else if name == "layerfs" && rest.len() > 3 && rest[0] == "workspace" && rest[1] == "exec"
        {
            workspace_script(&rest[2..], scope, out, depth);
        } else if name == "kubectl"
            && rest.iter().any(|word| word == "exec")
            && rest.iter().any(|word| word == "--")
        {
            let at = rest
                .iter()
                .position(|word| word == "--")
                .expect("checked above");
            nested(
                &quoted_join(&rest[at + 1..]),
                Some("k8s"),
                scope,
                out,
                depth,
            );
        } else if name == "find" {
            for flag in ["-exec", "-execdir", "-ok", "-okdir"] {
                let mut start = 0usize;
                while let Some(at) = rest[start..]
                    .iter()
                    .position(|word| word == flag)
                    .map(|found| found + start)
                {
                    start = at + 1;
                    let stop = rest[start..]
                        .iter()
                        .position(|word| word == ";" || word == "+")
                        .map_or(rest.len(), |found| found + start);
                    nested(&quoted_join(&rest[start..stop]), None, scope, out, depth);
                    start = stop;
                }
            }
        } else if name == "watch" {
            let inner = options_end(&rest, "n", 0, None);
            nested(&inner.join(" "), None, scope, out, depth);
        } else if name == "cd" || name == "pushd" {
            let target = rest
                .iter()
                .find(|word| !word.starts_with('-') || *word == "-")
                .map(String::as_str)
                .unwrap_or("~");
            let moved = expand(target, Some(&scope.variables));
            if target == "-" || (scope.cwd.is_empty() && !moved.starts_with('/')) {
                scope.cwd = String::new();
            } else {
                scope.cwd = if moved.contains('$') {
                    String::new()
                } else {
                    normpath(&join_path(&scope.cwd, &moved))
                };
            }
        } else if matches!(
            name.as_str(),
            "export" | "declare" | "local" | "readonly" | "typeset"
        ) {
            for word in &rest {
                if let Some((name, value)) = assign_split(word) {
                    let value = expand(value, Some(&scope.variables));
                    scope.variables.insert(name.to_string(), Value::from(value));
                }
            }
        }
        return made;
    }
    made
}

/// `layerfs workspace exec <workspace> <command> [--cwd D]`: read as if run in the Workspace's folder in a
/// Sandbox. This computer has no such folder, so nothing is looked up in the session's own by mistake.
fn workspace_script(rest: &[String], scope: &Scope, out: &mut Vec<Segment>, depth: usize) {
    let (mut named, mut folder, mut index) = (Vec::new(), String::new(), 0usize);
    while index < rest.len() {
        let word = rest[index].as_str();
        match word {
            "--cwd" | "--env" | "--caller" | "--with" => {
                index += 1;
                if word == "--cwd" {
                    folder = rest.get(index).cloned().unwrap_or_default();
                }
            }
            _ if word.starts_with("--cwd=") => folder = word["--cwd=".len()..].to_string(),
            _ if word.starts_with("--") => {}
            _ => named.push(word),
        }
        index += 1;
    }
    let (Some(workspace), Some(script)) = (named.first(), named.get(1)) else {
        return;
    };
    if script.trim().is_empty() {
        return;
    }
    if depth >= MAX_DEPTH {
        out.push(opaque(
            script,
            scope,
            &format!("more than {MAX_DEPTH} commands deep"),
        ));
        return;
    }
    let name = workspace.rsplit(':').next().unwrap_or("");
    let mut inner = scope.child(None);
    inner.cwd = normpath(&format!(
        "{}/{name}/{}",
        crate::layerfs::WORKSPACES,
        folder.trim_start_matches('/')
    ));
    read_str(script, &mut inner, out, depth + 1);
}

/// The script of ``sh -c SCRIPT`` (flags may be bundled, as in ``bash -lc``), else empty.
fn shell_script(rest: &[String]) -> String {
    let (mut index, mut wants) = (0usize, false);
    while index < rest.len() {
        let word = &rest[index];
        if (word.starts_with('-') || word.starts_with('+'))
            && word != "-"
            && word != "--"
            && !word.starts_with("--")
        {
            if word[1..].contains('c') {
                wants = true;
            }
            index += if word == "-o" || word == "+o" || word == "-O" || word == "+O" {
                2
            } else {
                1
            };
            continue;
        }
        if word.starts_with("--") {
            index += 1;
            continue;
        }
        return if wants { word.clone() } else { String::new() };
    }
    String::new()
}

/// (host, command) of an ``ssh`` invocation.
fn ssh_parts(rest: &[String]) -> (String, String) {
    let mut index = 0usize;
    while index < rest.len() {
        let word = &rest[index];
        let letters = word.chars().count();
        if word.starts_with('-') && letters > 1 {
            index += if letters == 2
                && SSH_VALUED.contains(word.chars().nth(1).expect("checked above"))
            {
                2
            } else {
                1
            };
            continue;
        }
        let host = word.rsplit('@').next().unwrap_or(word);
        return (host.to_string(), rest[index + 1..].join(" "));
    }
    (String::new(), String::new())
}

// --- tests --------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;
    use crate::util::TempDir;
    use std::path::Path;

    /// The Python oracle's answer for every command, recorded from `harness.shell.parse` with the
    /// scratch directory and home replaced by @DIR@ and @HOME@. Rewritten where this reader is
    /// different on purpose: `$(` and `${` on their own are a program not written as a name,
    /// which the Python read as a program of that name.
    static CASES: &str = r##"[{"command": "npm publish --tag next", "segments": [{"words": ["npm", "publish", "--tag", "next"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish --tag next", "full": "npm publish --tag next"}]}, {"command": "a && b || c ; d | e & f", "segments": [{"words": ["a"], "program": "a", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "a", "full": "a"}, {"words": ["b"], "program": "b", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "b", "full": "b"}, {"words": ["c"], "program": "c", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "c", "full": "c"}, {"words": ["d"], "program": "d", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "d", "full": "d"}, {"words": ["e"], "program": "e", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "e", "full": "e"}, {"words": ["f"], "program": "f", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "f", "full": "f"}]}, {"command": "a\nb\n\nc", "segments": [{"words": ["a"], "program": "a", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "a", "full": "a"}, {"words": ["b"], "program": "b", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "b", "full": "b"}, {"words": ["c"], "program": "c", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "c", "full": "c"}]}, {"command": "(a; b)", "segments": [{"words": ["a"], "program": "a", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "a", "full": "a"}, {"words": ["b"], "program": "b", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "b", "full": "b"}]}, {"command": "{ a; b; }", "segments": [{"words": ["a"], "program": "a", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "a", "full": "a"}, {"words": ["b"], "program": "b", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "b", "full": "b"}]}, {"command": "if true; then npm publish; else echo no; fi", "segments": [{"words": ["true"], "program": "true", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "true", "full": "true"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}, {"words": ["echo", "no"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo no", "full": "echo no"}]}, {"command": "for f in a b; do rm $f; done", "segments": [{"words": ["rm", "$f"], "program": "rm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "rm $f", "full": "rm $f"}]}, {"command": "while read line; do echo $line; done", "segments": [{"words": ["read", "line"], "program": "read", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "read line", "full": "read line"}, {"words": ["echo", "$line"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo $line", "full": "echo $line"}]}, {"command": "! npm publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "git commit -m 'npm publish' # npm publish", "segments": [{"words": ["git", "commit", "-m", "npm publish"], "program": "git", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "git commit -m 'npm publish'", "full": "git commit -m 'npm publish'"}]}, {"command": "echo \"a  b\" c", "segments": [{"words": ["echo", "a  b", "c"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo 'a  b' c", "full": "echo 'a  b' c"}]}, {"command": "echo it\\'s", "segments": [{"words": ["echo", "it's"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo 'it'\\''s'", "full": "echo 'it'\\''s'"}]}, {"command": "echo a#b", "segments": [{"words": ["echo", "a#b"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo 'a#b'", "full": "echo 'a#b'"}]}, {"command": "npm   publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "'npm' \"publish\"", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "npm \\\n  publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "FOO=1 BAR='two words' npm publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {"FOO": "1", "BAR": "two words"}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "FOO=1 BAR='two words' npm publish"}]}, {"command": "npm publish > out.log 2>&1", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [[">", "out.log"], [">&", "1"]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish > out.log >& 1", "full": "npm publish > out.log >& 1"}]}, {"command": "echo x >| f", "segments": [{"words": ["echo", "x"], "program": "echo", "env": {}, "redirects": [[">|", "f"]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo x >| f", "full": "echo x >| f"}]}, {"command": "echo x >>f", "segments": [{"words": ["echo", "x"], "program": "echo", "env": {}, "redirects": [[">>", "f"]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo x >> f", "full": "echo x >> f"}]}, {"command": "cd sub && npm publish", "segments": [{"words": ["cd", "sub"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd sub", "full": "cd sub"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@/sub", "text": "npm publish", "full": "npm publish"}]}, {"command": "cd sub; cd ..; ls", "segments": [{"words": ["cd", "sub"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd sub", "full": "cd sub"}, {"words": ["cd", ".."], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@/sub", "text": "cd ..", "full": "cd .."}, {"words": ["ls"], "program": "ls", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "ls", "full": "ls"}]}, {"command": "pushd sub && ls", "segments": [{"words": ["pushd", "sub"], "program": "pushd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "pushd sub", "full": "pushd sub"}, {"words": ["ls"], "program": "ls", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@/sub", "text": "ls", "full": "ls"}]}, {"command": "(cd sub; ls); pwd", "segments": [{"words": ["cd", "sub"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd sub", "full": "cd sub"}, {"words": ["ls"], "program": "ls", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@/sub", "text": "ls", "full": "ls"}, {"words": ["pwd"], "program": "pwd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "pwd", "full": "pwd"}]}, {"command": "export P=@DIR@/sub && cd $P && ls", "segments": [{"words": ["export", "P=@DIR@/sub"], "program": "export", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "export P=@DIR@/sub", "full": "export P=@DIR@/sub"}, {"words": ["cd", "$P"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd $P", "full": "cd $P"}, {"words": ["ls"], "program": "ls", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@/sub", "text": "ls", "full": "ls"}]}, {"command": "X=@DIR@; echo y > $X/file", "segments": [{"words": ["echo", "y"], "program": "echo", "env": {}, "redirects": [[">", "$X/file"]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo y > $X/file", "full": "echo y > $X/file"}]}, {"command": "sudo npm publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "sudo -u root npm publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "env A=b npm publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {"A": "b"}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "A=b npm publish"}]}, {"command": "nohup npm publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "time npm publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "timeout 60 npm publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "command npm publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "nice -n 5 npm publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "xargs npm publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "xargs -n1 npm publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "exec npm publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "stdbuf -oL npm publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "bash -c 'cd sub && npm publish'", "segments": [{"words": ["bash", "-c", "cd sub && npm publish"], "program": "bash", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "bash -c 'cd sub && npm publish'", "full": "bash -c 'cd sub && npm publish'"}, {"words": ["cd", "sub"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd sub", "full": "cd sub"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@/sub", "text": "npm publish", "full": "npm publish"}]}, {"command": "sh -lc \"cd sub && npm publish\"", "segments": [{"words": ["sh", "-lc", "cd sub && npm publish"], "program": "sh", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "sh -lc 'cd sub && npm publish'", "full": "sh -lc 'cd sub && npm publish'"}, {"words": ["cd", "sub"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd sub", "full": "cd sub"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@/sub", "text": "npm publish", "full": "npm publish"}]}, {"command": "bash <<EOF\ncd sub && npm publish\nEOF", "segments": [{"words": ["bash"], "program": "bash", "env": {}, "redirects": [["<<", "EOF"]], "stdin": "cd sub && npm publish\n", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "bash <<", "full": "bash <<"}, {"words": ["cd", "sub"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd sub", "full": "cd sub"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@/sub", "text": "npm publish", "full": "npm publish"}]}, {"command": "eval 'cd sub && npm publish'", "segments": [{"words": ["eval", "cd sub && npm publish"], "program": "eval", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "eval 'cd sub && npm publish'", "full": "eval 'cd sub && npm publish'"}, {"words": ["cd", "sub"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd sub", "full": "cd sub"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@/sub", "text": "npm publish", "full": "npm publish"}]}, {"command": "echo 'cd sub && npm publish' | sh", "segments": [{"words": ["echo", "cd sub && npm publish"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo 'cd sub && npm publish'", "full": "echo 'cd sub && npm publish'"}, {"words": ["sh"], "program": "sh", "env": {}, "redirects": [], "stdin": "cd sub && npm publish", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "sh", "full": "sh"}, {"words": ["cd", "sub"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd sub", "full": "cd sub"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@/sub", "text": "npm publish", "full": "npm publish"}]}, {"command": "zsh -c 'cd sub; npm publish'", "segments": [{"words": ["zsh", "-c", "cd sub; npm publish"], "program": "zsh", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "zsh -c 'cd sub; npm publish'", "full": "zsh -c 'cd sub; npm publish'"}, {"words": ["cd", "sub"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd sub", "full": "cd sub"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@/sub", "text": "npm publish", "full": "npm publish"}]}, {"command": "python3 -m twine upload dist/*", "segments": [{"words": ["twine", "upload", "dist/*"], "program": "twine", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "twine upload dist/*", "full": "twine upload dist/*"}]}, {"command": "uv run twine upload x", "segments": [{"words": ["twine", "upload", "x"], "program": "twine", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "twine upload x", "full": "twine upload x"}]}, {"command": "npx changeset publish", "segments": [{"words": ["changeset", "publish"], "program": "changeset", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "changeset publish", "full": "changeset publish"}]}, {"command": "pipx run twine upload x", "segments": [{"words": ["twine", "upload", "x"], "program": "twine", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "twine upload x", "full": "twine upload x"}]}, {"command": "echo $(npm publish)", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}, {"words": ["echo", "$(npm publish)"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo '$(npm publish)'", "full": "echo '$(npm publish)'"}]}, {"command": "echo `npm publish`", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}, {"words": ["echo", "`npm publish`"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo '`npm publish`'", "full": "echo '`npm publish`'"}]}, {"command": "X=\"$(npm publish)\"", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "echo '$(npm publish)'", "segments": [{"words": ["echo", "$(npm publish)"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo '$(npm publish)'", "full": "echo '$(npm publish)'"}]}, {"command": "mysql -h db <<EOF\nDROP TABLE x;\nEOF", "segments": [{"words": ["mysql", "-h", "db"], "program": "mysql", "env": {}, "redirects": [["<<", "EOF"]], "stdin": "DROP TABLE x;\n", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "mysql -h db <<", "full": "mysql -h db <<"}]}, {"command": "mysql -h db <<-EOF\n\tDROP TABLE x;\n\tEOF", "segments": [{"words": ["mysql", "-h", "db"], "program": "mysql", "env": {}, "redirects": [["<<-", "EOF"]], "stdin": "\tDROP TABLE x;\n", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "mysql -h db <<-", "full": "mysql -h db <<-"}]}, {"command": "mysql -h db <<< 'drop table x'", "segments": [{"words": ["mysql", "-h", "db"], "program": "mysql", "env": {}, "redirects": [["<<<", "drop table x"]], "stdin": "drop table x", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "mysql -h db <<< 'drop table x'", "full": "mysql -h db <<< 'drop table x'"}]}, {"command": "mysql < drop.sql", "segments": [{"words": ["mysql"], "program": "mysql", "env": {}, "redirects": [["<", "drop.sql"]], "stdin": "", "inputs": ["drop.sql"], "remote": "", "cwd": "@DIR@", "text": "mysql < drop.sql", "full": "mysql < drop.sql"}]}, {"command": "cat a.sql b.sql | mysql -h db", "segments": [{"words": ["cat", "a.sql", "b.sql"], "program": "cat", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cat a.sql b.sql", "full": "cat a.sql b.sql"}, {"words": ["mysql", "-h", "db"], "program": "mysql", "env": {}, "redirects": [], "stdin": "", "inputs": ["a.sql", "b.sql"], "remote": "", "cwd": "@DIR@", "text": "mysql -h db", "full": "mysql -h db"}]}, {"command": "echo 'drop table x' | mysql -h db", "segments": [{"words": ["echo", "drop table x"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo 'drop table x'", "full": "echo 'drop table x'"}, {"words": ["mysql", "-h", "db"], "program": "mysql", "env": {}, "redirects": [], "stdin": "drop table x", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "mysql -h db", "full": "mysql -h db"}]}, {"command": "printf 'FLUSHALL\\n' | redis-cli -h c", "segments": [{"words": ["printf", "FLUSHALL\\n"], "program": "printf", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "printf 'FLUSHALL\\n'", "full": "printf 'FLUSHALL\\n'"}, {"words": ["redis-cli", "-h", "c"], "program": "redis-cli", "env": {}, "redirects": [], "stdin": "FLUSHALL\\n", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "redis-cli -h c", "full": "redis-cli -h c"}]}, {"command": "ssh -p 22 deploy@prod-1 'systemctl restart app; echo ok'", "segments": [{"words": ["ssh", "-p", "22", "deploy@prod-1", "systemctl restart app; echo ok"], "program": "ssh", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "ssh -p 22 deploy@prod-1 'systemctl restart app; echo ok'", "full": "ssh -p 22 deploy@prod-1 'systemctl restart app; echo ok'"}, {"words": ["systemctl", "restart", "app"], "program": "systemctl", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "prod-1", "cwd": "", "text": "systemctl restart app", "full": "systemctl restart app"}, {"words": ["echo", "ok"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "prod-1", "cwd": "", "text": "echo ok", "full": "echo ok"}]}, {"command": "kubectl exec -it pg-0 -- psql -c 'select 1'", "segments": [{"words": ["kubectl", "exec", "-it", "pg-0", "--", "psql", "-c", "select 1"], "program": "kubectl", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "kubectl exec -it pg-0 -- psql -c 'select 1'", "full": "kubectl exec -it pg-0 -- psql -c 'select 1'"}, {"words": ["psql", "-c", "select 1"], "program": "psql", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "k8s", "cwd": "", "text": "psql -c 'select 1'", "full": "psql -c 'select 1'"}]}, {"command": "ssh prod-1", "segments": [{"words": ["ssh", "prod-1"], "program": "ssh", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "ssh prod-1", "full": "ssh prod-1"}]}, {"command": "find . -name x -exec rm {} +", "segments": [{"words": ["find", ".", "-name", "x", "-exec", "rm", "{}", "+"], "program": "find", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "find . -name x -exec rm {} +", "full": "find . -name x -exec rm {} +"}, {"words": ["rm", "{}"], "program": "rm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "rm {}", "full": "rm {}"}]}, {"command": "find . -name package.json -execdir npm publish ';'", "segments": [{"words": ["find", ".", "-name", "package.json", "-execdir", "npm", "publish", ";"], "program": "find", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "find . -name package.json -execdir npm publish ';'", "full": "find . -name package.json -execdir npm publish ';'"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "cat sub/../sub/file", "segments": [{"words": ["cat", "sub/../sub/file"], "program": "cat", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cat sub/../sub/file", "full": "cat sub/../sub/file"}]}, {"command": "ssh host 'cat file'", "segments": [{"words": ["ssh", "host", "cat file"], "program": "ssh", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "ssh host 'cat file'", "full": "ssh host 'cat file'"}, {"words": ["cat", "file"], "program": "cat", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "host", "cwd": "", "text": "cat file", "full": "cat file"}]}, {"command": "cat ~/x", "segments": [{"words": ["cat", "~/x"], "program": "cat", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cat ~/x", "full": "cat ~/x"}]}, {"command": "cat ~/.harness/policy.toml", "segments": [{"words": ["cat", "~/.harness/policy.toml"], "program": "cat", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cat ~/.harness/policy.toml", "full": "cat ~/.harness/policy.toml"}]}, {"command": "echo $HOME/x", "segments": [{"words": ["echo", "$HOME/x"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo $HOME/x", "full": "echo $HOME/x"}]}, {"command": "echo ${HOME}/x", "segments": [{"words": ["echo", "${HOME}/x"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo ${HOME}/x", "full": "echo ${HOME}/x"}]}, {"command": "echo '$HOME' $UNSET/x", "segments": [{"words": ["echo", "$HOME", "$UNSET/x"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo $HOME $UNSET/x", "full": "echo $HOME $UNSET/x"}]}, {"command": "diff <(git log a) <(git log b)", "segments": [{"words": ["git", "log", "a"], "program": "git", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "git log a", "full": "git log a"}, {"words": ["git", "log", "b"], "program": "git", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "git log b", "full": "git log b"}, {"words": ["diff", "<(git log a)", "<(git log b)"], "program": "diff", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "diff '<(git log a)' '<(git log b)'", "full": "diff '<(git log a)' '<(git log b)'"}]}, {"command": "echo $'a\\tb'", "segments": [{"words": ["echo", "a\tb"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo 'a\tb'", "full": "echo 'a\tb'"}]}, {"command": "echo $((1+2))", "segments": [{"words": ["echo", "$((1+2))"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo '$((1+2))'", "full": "echo '$((1+2))'"}]}, {"command": "watch -n 5 make test", "segments": [{"words": ["watch", "-n", "5", "make", "test"], "program": "watch", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "watch -n 5 make test", "full": "watch -n 5 make test"}, {"words": ["make", "test"], "program": "make", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "make test", "full": "make test"}]}, {"command": "su -c 'shutdown now'", "segments": [{"words": ["su", "-c", "shutdown now"], "program": "su", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "su -c 'shutdown now'", "full": "su -c 'shutdown now'"}, {"words": ["shutdown", "now"], "program": "shutdown", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "shutdown now", "full": "shutdown now"}]}, {"command": "flock /tmp/lock -c 'npm publish'", "segments": [{"words": ["flock", "/tmp/lock", "-c", "npm publish"], "program": "flock", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "flock /tmp/lock -c 'npm publish'", "full": "flock /tmp/lock -c 'npm publish'"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "script -q /dev/null harness auth approve R-1", "segments": [{"words": ["script", "-q", "/dev/null", "harness", "auth", "approve", "R-1"], "program": "script", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "script -q /dev/null harness auth approve R-1", "full": "script -q /dev/null harness auth approve R-1"}]}, {"command": "tmux send-keys -t 0 'harness auth approve R-1' Enter", "segments": [{"words": ["tmux", "send-keys", "-t", "0", "harness auth approve R-1", "Enter"], "program": "tmux", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "tmux send-keys -t 0 'harness auth approve R-1' Enter", "full": "tmux send-keys -t 0 'harness auth approve R-1' Enter"}]}, {"command": "expect -c 'spawn harness auth approve R-1; expect eof'", "segments": [{"words": ["expect", "-c", "spawn harness auth approve R-1; expect eof"], "program": "expect", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "expect -c 'spawn harness auth approve R-1; expect eof'", "full": "expect -c 'spawn harness auth approve R-1; expect eof'"}]}, {"command": "python3 -c \"import pty; pty.spawn(['harness','auth','approve','R-1'])\"", "segments": [{"words": ["python3", "-c", "import pty; pty.spawn(['harness','auth','approve','R-1'])"], "program": "python3", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "python3 -c 'import pty; pty.spawn(['\\''harness'\\'','\\''auth'\\'','\\''approve'\\'','\\''R-1'\\''])'", "full": "python3 -c 'import pty; pty.spawn(['\\''harness'\\'','\\''auth'\\'','\\''approve'\\'','\\''R-1'\\''])'"}]}, {"command": "ssh -t localhost 'harness auth approve R-1'", "segments": [{"words": ["ssh", "-t", "localhost", "harness auth approve R-1"], "program": "ssh", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "ssh -t localhost 'harness auth approve R-1'", "full": "ssh -t localhost 'harness auth approve R-1'"}, {"words": ["harness", "auth", "approve", "R-1"], "program": "harness", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "localhost", "cwd": "", "text": "harness auth approve R-1", "full": "harness auth approve R-1"}]}, {"command": "taskset 0-3 make test", "segments": [{"words": ["make", "test"], "program": "make", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "make test", "full": "make test"}]}, {"command": "ionice -c2 make test", "segments": [{"words": ["make", "test"], "program": "make", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "make test", "full": "make test"}]}, {"command": "sudo -Hu root git push --force origin main", "segments": [{"words": ["git", "push", "--force", "origin", "main"], "program": "git", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "git push --force origin main", "full": "git push --force origin main"}]}, {"command": "terraform -chdir=envs/prod destroy", "segments": [{"words": ["terraform", "-chdir=envs/prod", "destroy"], "program": "terraform", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "terraform -chdir=envs/prod destroy", "full": "terraform -chdir=envs/prod destroy"}]}, {"command": "aws --profile prod s3 rb s3://b", "segments": [{"words": ["aws", "--profile", "prod", "s3", "rb", "s3://b"], "program": "aws", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "aws --profile prod s3 rb s3://b", "full": "aws --profile prod s3 rb s3://b"}]}, {"command": "pnpm exec changeset publish", "segments": [{"words": ["changeset", "publish"], "program": "changeset", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "changeset publish", "full": "changeset publish"}]}, {"command": "yarn dlx changeset publish", "segments": [{"words": ["changeset", "publish"], "program": "changeset", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "changeset publish", "full": "changeset publish"}]}, {"command": "poetry run twine upload x", "segments": [{"words": ["twine", "upload", "x"], "program": "twine", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "twine upload x", "full": "twine upload x"}]}, {"command": "bundle exec rake release", "segments": [{"words": ["rake", "release"], "program": "rake", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "rake release", "full": "rake release"}]}, {"command": "mise x -- node make.js", "segments": [{"words": ["node", "make.js"], "program": "node", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "node make.js", "full": "node make.js"}]}, {"command": "doppler run -- ./deploy.sh", "segments": [{"words": ["deploy.sh"], "program": "./deploy.sh", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "deploy.sh", "full": "deploy.sh"}]}, {"command": "uv run --with build twine upload x", "segments": [{"words": ["twine", "upload", "x"], "program": "twine", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "twine upload x", "full": "twine upload x"}]}, {"command": "env -S 'npm publish --tag next'", "segments": [{"words": ["env", "-S", "npm publish --tag next"], "program": "env", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "env -S 'npm publish --tag next'", "full": "env -S 'npm publish --tag next'"}, {"words": ["npm", "publish", "--tag", "next"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish --tag next", "full": "npm publish --tag next"}]}, {"command": "echo \"`npm publish` done\"", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}, {"words": ["echo", "`npm publish` done"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo '`npm publish` done'", "full": "echo '`npm publish` done'"}]}, {"command": "git -C sub push --force origin main", "segments": [{"words": ["git", "-C", "sub", "push", "--force", "origin", "main"], "program": "git", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "git -C sub push --force origin main", "full": "git -C sub push --force origin main"}]}, {"command": "git -C /elsewhere push --force origin main", "segments": [{"words": ["git", "-C", "/elsewhere", "push", "--force", "origin", "main"], "program": "git", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "git -C /elsewhere push --force origin main", "full": "git -C /elsewhere push --force origin main"}]}, {"command": "git --git-dir=.git push --force origin main", "segments": [{"words": ["git", "--git-dir=.git", "push", "--force", "origin", "main"], "program": "git", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "git --git-dir=.git push --force origin main", "full": "git --git-dir=.git push --force origin main"}]}, {"command": "sed -i '' s/3/1/ ~/.harness/engineer.toml", "segments": [{"words": ["sed", "-i", "", "s/3/1/", "~/.harness/engineer.toml"], "program": "sed", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "sed -i '' s/3/1/ ~/.harness/engineer.toml", "full": "sed -i '' s/3/1/ ~/.harness/engineer.toml"}]}, {"command": "export H=~/.harness && cp /tmp/p.toml $H/policy.toml", "segments": [{"words": ["export", "H=~/.harness"], "program": "export", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "export H=~/.harness", "full": "export H=~/.harness"}, {"words": ["cp", "/tmp/p.toml", "$H/policy.toml"], "program": "cp", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cp /tmp/p.toml $H/policy.toml", "full": "cp /tmp/p.toml $H/policy.toml"}]}, {"command": "cd ~/.harness && rm policy.toml", "segments": [{"words": ["cd", "~/.harness"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd ~/.harness", "full": "cd ~/.harness"}, {"words": ["rm", "policy.toml"], "program": "rm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@HOME@/.harness", "text": "rm policy.toml", "full": "rm policy.toml"}]}, {"command": "D=$HOME/.harness; echo x > $D/policy.toml", "segments": [{"words": ["echo", "x"], "program": "echo", "env": {}, "redirects": [[">", "$D/policy.toml"]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo x > $D/policy.toml", "full": "echo x > $D/policy.toml"}]}, {"command": "python3 - <<EOF\nopen('@DIR@/auth.json','w')\nEOF", "segments": [{"words": ["python3", "-"], "program": "python3", "env": {}, "redirects": [["<<", "EOF"]], "stdin": "open('@DIR@/auth.json','w')\n", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "python3 - <<", "full": "python3 - <<"}]}, {"command": "bash <<-'EOF'\n\techo indented\n\tEOF", "segments": [{"words": ["bash"], "program": "bash", "env": {}, "redirects": [["<<-", "EOF"]], "stdin": "\techo indented\n", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "bash <<-", "full": "bash <<-"}, {"words": ["echo", "indented"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo indented", "full": "echo indented"}]}, {"command": "npm publish 2>&1 | tee log.txt", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [[">&", "1"]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish >& 1", "full": "npm publish >& 1"}, {"words": ["tee", "log.txt"], "program": "tee", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "tee log.txt", "full": "tee log.txt"}]}, {"command": "nohup npm publish &", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "npm publish > /dev/null 2>/dev/null <&-", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [[">", "/dev/null"], [">", "/dev/null"], ["<&", "-"]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish > /dev/null > /dev/null <& -", "full": "npm publish > /dev/null > /dev/null <& -"}]}, {"command": "echo one; echo two > f1 > f2", "segments": [{"words": ["echo", "one"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo one", "full": "echo one"}, {"words": ["echo", "two"], "program": "echo", "env": {}, "redirects": [[">", "f1"], [">", "f2"]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo two > f1 > f2", "full": "echo two > f1 > f2"}]}, {"command": "tr a-z A-Z < in.txt | sort > out.txt 2> err.txt", "segments": [{"words": ["tr", "a-z", "A-Z"], "program": "tr", "env": {}, "redirects": [["<", "in.txt"]], "stdin": "", "inputs": ["in.txt"], "remote": "", "cwd": "@DIR@", "text": "tr a-z A-Z < in.txt", "full": "tr a-z A-Z < in.txt"}, {"words": ["sort"], "program": "sort", "env": {}, "redirects": [[">", "out.txt"], [">", "err.txt"]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "sort > out.txt > err.txt", "full": "sort > out.txt > err.txt"}]}, {"command": "psql \\gexec", "segments": [{"words": ["psql", "gexec"], "program": "psql", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "psql gexec", "full": "psql gexec"}]}, {"command": "grep -r 'DROP TABLE' migrations/", "segments": [{"words": ["grep", "-r", "DROP TABLE", "migrations/"], "program": "grep", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "grep -r 'DROP TABLE' migrations/", "full": "grep -r 'DROP TABLE' migrations/"}]}, {"command": "kubectl -n shop delete pvc data-0", "segments": [{"words": ["kubectl", "-n", "shop", "delete", "pvc", "data-0"], "program": "kubectl", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "kubectl -n shop delete pvc data-0", "full": "kubectl -n shop delete pvc data-0"}]}, {"command": "kubectl exec -it pg-0 -- psql -c 'select 1' > /dev/null", "segments": [{"words": ["kubectl", "exec", "-it", "pg-0", "--", "psql", "-c", "select 1"], "program": "kubectl", "env": {}, "redirects": [[">", "/dev/null"]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "kubectl exec -it pg-0 -- psql -c 'select 1' > /dev/null", "full": "kubectl exec -it pg-0 -- psql -c 'select 1' > /dev/null"}, {"words": ["psql", "-c", "select 1"], "program": "psql", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "k8s", "cwd": "", "text": "psql -c 'select 1'", "full": "psql -c 'select 1'"}]}, {"command": "git push --force-with-lease=main origin main", "segments": [{"words": ["git", "push", "--force-with-lease=main", "origin", "main"], "program": "git", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "git push --force-with-lease=main origin main", "full": "git push --force-with-lease=main origin main"}]}, {"command": "git push --quiet --force origin main", "segments": [{"words": ["git", "push", "--quiet", "--force", "origin", "main"], "program": "git", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "git push --quiet --force origin main", "full": "git push --quiet --force origin main"}]}, {"command": "git -c advice.forcePush=false push --force origin main", "segments": [{"words": ["git", "-c", "advice.forcePush=false", "push", "--force", "origin", "main"], "program": "git", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "git -c advice.forcePush=false push --force origin main", "full": "git -c advice.forcePush=false push --force origin main"}]}, {"command": "", "segments": []}, {"command": "   ", "segments": []}, {"command": "'unterminated", "segments": [{"words": ["unterminated"], "program": "unterminated", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "unterminated", "full": "unterminated"}]}, {"command": "\"also unterminated", "segments": [{"words": ["also unterminated"], "program": "also unterminated", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "'also unterminated'", "full": "'also unterminated'"}]}, {"command": "echo $(", "segments": [{"words": ["echo", "$("], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo '$('", "full": "echo '$('"}]}, {"command": "echo `", "segments": [{"words": ["echo", "`"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo '`'", "full": "echo '`'"}]}, {"command": "(((( ", "segments": []}, {"command": "))))", "segments": []}, {"command": "a |", "segments": [{"words": ["a"], "program": "a", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "a", "full": "a"}]}, {"command": "| a", "segments": [{"words": ["a"], "program": "a", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "a", "full": "a"}]}, {"command": "&&", "segments": []}, {"command": "echo <<EOF", "segments": [{"words": ["echo"], "program": "echo", "env": {}, "redirects": [["<<", "EOF"]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo <<", "full": "echo <<"}]}, {"command": "echo <<", "segments": [{"words": ["echo"], "program": "echo", "env": {}, "redirects": [["<<", ""]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo <<", "full": "echo <<"}]}, {"command": "if then fi", "segments": []}, {"command": "cd", "segments": [{"words": ["cd"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd", "full": "cd"}]}, {"command": "cd ''", "segments": [{"words": ["cd", ""], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd ''", "full": "cd ''"}]}, {"command": "\u0000\u0001\u0002", "segments": [{"words": ["\u0000\u0001\u0002"], "program": "\u0000\u0001\u0002", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "'\u0000\u0001\u0002'", "full": "'\u0000\u0001\u0002'"}]}, {"command": "echo \\", "segments": [{"words": ["echo"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo", "full": "echo"}]}, {"command": ";;;", "segments": []}, {"command": "bash -c", "segments": [{"words": ["bash", "-c"], "program": "bash", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "bash -c", "full": "bash -c"}]}, {"command": "ssh", "segments": [{"words": ["ssh"], "program": "ssh", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "ssh", "full": "ssh"}]}, {"command": "sudo", "segments": [{"words": ["sudo"], "program": "sudo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "sudo", "full": "sudo"}]}, {"command": "env", "segments": [{"words": ["env"], "program": "env", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "env", "full": "env"}]}, {"command": "xargs", "segments": [{"words": ["xargs"], "program": "xargs", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "xargs", "full": "xargs"}]}, {"command": "{", "segments": []}, {"command": "}", "segments": []}, {"command": "$(", "segments": [{"words": ["$("], "program": "", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "'$('", "full": "'$('"}]}, {"command": "${", "segments": [{"words": ["${"], "program": "", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "${", "full": "${"}]}, {"command": "a=$(b=$(c=$(d)))", "segments": [{"words": ["d"], "program": "d", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "d", "full": "d"}]}, {"command": "echo 'a b'", "segments": [{"words": ["echo", "a b"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo 'a b'", "full": "echo 'a b'"}]}, {"command": "echo ''", "segments": [{"words": ["echo", ""], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo ''", "full": "echo ''"}]}, {"command": "echo 'it'\\''s'", "segments": [{"words": ["echo", "it's"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo 'it'\\''s'", "full": "echo 'it'\\''s'"}]}, {"command": "echo $HOME", "segments": [{"words": ["echo", "$HOME"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo $HOME", "full": "echo $HOME"}]}, {"command": "echo 'a;b'", "segments": [{"words": ["echo", "a;b"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo 'a;b'", "full": "echo 'a;b'"}]}, {"command": "echo *.txt", "segments": [{"words": ["echo", "*.txt"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo *.txt", "full": "echo *.txt"}]}, {"command": "echo 'ü'", "segments": [{"words": ["echo", "ü"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo 'ü'", "full": "echo 'ü'"}]}, {"command": "npm publish 2>&1 || echo failed; npm publish --dry-run && echo ok", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [[">&", "1"]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish >& 1", "full": "npm publish >& 1"}, {"words": ["echo", "failed"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo failed", "full": "echo failed"}, {"words": ["npm", "publish", "--dry-run"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish --dry-run", "full": "npm publish --dry-run"}, {"words": ["echo", "ok"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo ok", "full": "echo ok"}]}, {"command": "true || npm publish", "segments": [{"words": ["true"], "program": "true", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "true", "full": "true"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "true && npm publish || echo no", "segments": [{"words": ["true"], "program": "true", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "true", "full": "true"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}, {"words": ["echo", "no"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo no", "full": "echo no"}]}, {"command": "echo ok & npm publish", "segments": [{"words": ["echo", "ok"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo ok", "full": "echo ok"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "(cd sub && npm publish) && (npm publish)", "segments": [{"words": ["cd", "sub"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd sub", "full": "cd sub"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@/sub", "text": "npm publish", "full": "npm publish"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "git commit -am 'wip'", "segments": [{"words": ["git", "commit", "-am", "wip"], "program": "git", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "git commit -am wip", "full": "git commit -am wip"}]}, {"command": "ssh staging 'systemctl restart app'", "segments": [{"words": ["ssh", "staging", "systemctl restart app"], "program": "ssh", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "ssh staging 'systemctl restart app'", "full": "ssh staging 'systemctl restart app'"}, {"words": ["systemctl", "restart", "app"], "program": "systemctl", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "staging", "cwd": "", "text": "systemctl restart app", "full": "systemctl restart app"}]}, {"command": "bash -c 'cd @DIR@ && npm publish'", "segments": [{"words": ["bash", "-c", "cd @DIR@ && npm publish"], "program": "bash", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "bash -c 'cd @DIR@ && npm publish'", "full": "bash -c 'cd @DIR@ && npm publish'"}, {"words": ["cd", "@DIR@"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd @DIR@", "full": "cd @DIR@"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "(cd @DIR@; terraform destroy)", "segments": [{"words": ["cd", "@DIR@"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd @DIR@", "full": "cd @DIR@"}, {"words": ["terraform", "destroy"], "program": "terraform", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "terraform destroy", "full": "terraform destroy"}]}, {"command": "cd @DIR@ && npm publish", "segments": [{"words": ["cd", "@DIR@"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd @DIR@", "full": "cd @DIR@"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "git -C @DIR@ push --force origin main", "segments": [{"words": ["git", "-C", "@DIR@", "push", "--force", "origin", "main"], "program": "git", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "git -C @DIR@ push --force origin main", "full": "git -C @DIR@ push --force origin main"}]}, {"command": "find . -maxdepth 1 -name package.json -exec npm publish \\;", "segments": [{"words": ["find", ".", "-maxdepth", "1", "-name", "package.json", "-exec", "npm", "publish", ";"], "program": "find", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "find . -maxdepth 1 -name package.json -exec npm publish ';'", "full": "find . -maxdepth 1 -name package.json -exec npm publish ';'"}, {"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "diff <(ls a) <(ls b)", "segments": [{"words": ["ls", "a"], "program": "ls", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "ls a", "full": "ls a"}, {"words": ["ls", "b"], "program": "ls", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "ls b", "full": "ls b"}, {"words": ["diff", "<(ls a)", "<(ls b)"], "program": "diff", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "diff '<(ls a)' '<(ls b)'", "full": "diff '<(ls a)' '<(ls b)'"}]}, {"command": "grep foo >(gzip > f.gz)", "segments": [{"words": ["gzip"], "program": "gzip", "env": {}, "redirects": [[">", "f.gz"]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "gzip > f.gz", "full": "gzip > f.gz"}, {"words": ["grep", "foo", ">(gzip > f.gz)"], "program": "grep", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "grep foo '>(gzip > f.gz)'", "full": "grep foo '>(gzip > f.gz)'"}]}, {"command": "cat f |& grep x", "segments": [{"words": ["cat", "f"], "program": "cat", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cat f", "full": "cat f"}, {"words": ["grep", "x"], "program": "grep", "env": {}, "redirects": [], "stdin": "", "inputs": ["f"], "remote": "", "cwd": "@DIR@", "text": "grep x", "full": "grep x"}]}, {"command": "echo \"a$(echo b)c\"", "segments": [{"words": ["echo", "b"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo b", "full": "echo b"}, {"words": ["echo", "a$(echo b)c"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo 'a$(echo b)c'", "full": "echo 'a$(echo b)c'"}]}, {"command": "FOO=$(date) cmd", "segments": [{"words": ["date"], "program": "date", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "date", "full": "date"}, {"words": ["cmd"], "program": "cmd", "env": {"FOO": "$(date)"}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cmd", "full": "FOO='$(date)' cmd"}]}, {"command": "xargs -I{} cp {} /dst", "segments": [{"words": ["cp", "{}", "/dst"], "program": "cp", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cp {} /dst", "full": "cp {} /dst"}]}, {"command": "xargs --max-args=2 echo", "segments": [{"words": ["echo"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo", "full": "echo"}]}, {"command": "env --unset=PATH npm publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "sudo --login npm publish", "segments": [{"words": ["npm", "publish"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm publish", "full": "npm publish"}]}, {"command": "timeout --kill-after=10 30 make", "segments": [{"words": ["make"], "program": "make", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "make", "full": "make"}]}, {"command": "nice -10 make", "segments": [{"words": ["make"], "program": "make", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "make", "full": "make"}]}, {"command": "cd - && pwd", "segments": [{"words": ["cd", "-"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd -", "full": "cd -"}, {"words": ["pwd"], "program": "pwd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "", "text": "pwd", "full": "pwd"}]}, {"command": "cd /tmp/x && cd ..", "segments": [{"words": ["cd", "/tmp/x"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd /tmp/x", "full": "cd /tmp/x"}, {"words": ["cd", ".."], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "/tmp/x", "text": "cd ..", "full": "cd .."}]}, {"command": "echo \\`npm publish\\`", "segments": [{"words": ["echo", "`npm", "publish`"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo '`npm' 'publish`'", "full": "echo '`npm' 'publish`'"}]}, {"command": "echo \"it's\"", "segments": [{"words": ["echo", "it's"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo 'it'\\''s'", "full": "echo 'it'\\''s'"}]}, {"command": "a && (b; c) || { d; }", "segments": [{"words": ["a"], "program": "a", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "a", "full": "a"}, {"words": ["b"], "program": "b", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "b", "full": "b"}, {"words": ["c"], "program": "c", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "c", "full": "c"}, {"words": ["d"], "program": "d", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "d", "full": "d"}]}, {"command": "ssh -L 8080:localhost:80 host 'tail -f /var/log/app'", "segments": [{"words": ["ssh", "-L", "8080:localhost:80", "host", "tail -f /var/log/app"], "program": "ssh", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "ssh -L 8080:localhost:80 host 'tail -f /var/log/app'", "full": "ssh -L 8080:localhost:80 host 'tail -f /var/log/app'"}, {"words": ["tail", "-f", "/var/log/app"], "program": "tail", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "host", "cwd": "", "text": "tail -f /var/log/app", "full": "tail -f /var/log/app"}]}, {"command": "kubectl logs -f pod/x", "segments": [{"words": ["kubectl", "logs", "-f", "pod/x"], "program": "kubectl", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "kubectl logs -f pod/x", "full": "kubectl logs -f pod/x"}]}, {"command": "git push --force-with-lease=main:abc123 origin main", "segments": [{"words": ["git", "push", "--force-with-lease=main:abc123", "origin", "main"], "program": "git", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "git push --force-with-lease=main:abc123 origin main", "full": "git push --force-with-lease=main:abc123 origin main"}]}, {"command": "mysql -e 'select 1' -h db2", "segments": [{"words": ["mysql", "-e", "select 1", "-h", "db2"], "program": "mysql", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "mysql -e 'select 1' -h db2", "full": "mysql -e 'select 1' -h db2"}]}, {"command": "tar czf - . | ssh host 'tar xzf -'", "segments": [{"words": ["tar", "czf", "-", "."], "program": "tar", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "tar czf - .", "full": "tar czf - ."}, {"words": ["ssh", "host", "tar xzf -"], "program": "ssh", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "ssh host 'tar xzf -'", "full": "ssh host 'tar xzf -'"}, {"words": ["tar", "xzf", "-"], "program": "tar", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "host", "cwd": "", "text": "tar xzf -", "full": "tar xzf -"}]}, {"command": "find /etc -name '*.conf' -exec cp {} /tmp/ \\;", "segments": [{"words": ["find", "/etc", "-name", "*.conf", "-exec", "cp", "{}", "/tmp/", ";"], "program": "find", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "find /etc -name *.conf -exec cp {} /tmp/ ';'", "full": "find /etc -name *.conf -exec cp {} /tmp/ ';'"}, {"words": ["cp", "{}", "/tmp/"], "program": "cp", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cp {} /tmp/", "full": "cp {} /tmp/"}]}, {"command": "watch -d npm test", "segments": [{"words": ["watch", "-d", "npm", "test"], "program": "watch", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "watch -d npm test", "full": "watch -d npm test"}, {"words": ["npm", "test"], "program": "npm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "npm test", "full": "npm test"}]}, {"command": "echo ${UNTERMINATED", "segments": [{"words": ["echo", "${UNTERMINATED"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo ${UNTERMINATED", "full": "echo ${UNTERMINATED"}]}, {"command": "cmd <&3", "segments": [{"words": ["cmd"], "program": "cmd", "env": {}, "redirects": [["<&", "3"]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cmd <& 3", "full": "cmd <& 3"}]}, {"command": "cmd 3< file", "segments": [{"words": ["cmd"], "program": "cmd", "env": {}, "redirects": [["<", "file"]], "stdin": "", "inputs": ["file"], "remote": "", "cwd": "@DIR@", "text": "cmd < file", "full": "cmd < file"}]}, {"command": "echo 'harness auth approve R-1' | at now", "segments": [{"words": ["echo", "harness auth approve R-1"], "program": "echo", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo 'harness auth approve R-1'", "full": "echo 'harness auth approve R-1'"}, {"words": ["at", "now"], "program": "at", "env": {}, "redirects": [], "stdin": "harness auth approve R-1", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "at now", "full": "at now"}]}, {"command": "osascript -e 'tell application \"Terminal\" to do script \"harness auth approve R-1\"'", "segments": [{"words": ["osascript", "-e", "tell application \"Terminal\" to do script \"harness auth approve R-1\""], "program": "osascript", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "osascript -e 'tell application \"Terminal\" to do script \"harness auth approve R-1\"'", "full": "osascript -e 'tell application \"Terminal\" to do script \"harness auth approve R-1\"'"}]}, {"command": "socat - EXEC:'harness auth approve R-1',pty", "segments": [{"words": ["socat", "-", "EXEC:harness auth approve R-1,pty"], "program": "socat", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "socat - 'EXEC:harness auth approve R-1,pty'", "full": "socat - 'EXEC:harness auth approve R-1,pty'"}]}, {"command": "python3 -m harness auth revoke G-1", "segments": [{"words": ["harness", "auth", "revoke", "G-1"], "program": "harness", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "harness auth revoke G-1", "full": "harness auth revoke G-1"}]}, {"command": "harness -C /repo auth deny R-1", "segments": [{"words": ["harness", "-C", "/repo", "auth", "deny", "R-1"], "program": "harness", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "harness -C /repo auth deny R-1", "full": "harness -C /repo auth deny R-1"}]}, {"command": "eval 'harness auth approve R-1'", "segments": [{"words": ["eval", "harness auth approve R-1"], "program": "eval", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "eval 'harness auth approve R-1'", "full": "eval 'harness auth approve R-1'"}, {"words": ["harness", "auth", "approve", "R-1"], "program": "harness", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "harness auth approve R-1", "full": "harness auth approve R-1"}]}, {"command": "cd /tmp && harness auth approve R-1", "segments": [{"words": ["cd", "/tmp"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd /tmp", "full": "cd /tmp"}, {"words": ["harness", "auth", "approve", "R-1"], "program": "harness", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "/tmp", "text": "harness auth approve R-1", "full": "harness auth approve R-1"}]}, {"command": "harness auth approve R-1 --always", "segments": [{"words": ["harness", "auth", "approve", "R-1", "--always"], "program": "harness", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "harness auth approve R-1 --always", "full": "harness auth approve R-1 --always"}]}, {"command": "setsid harness auth approve R-1", "segments": [{"words": ["harness", "auth", "approve", "R-1"], "program": "harness", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "harness auth approve R-1", "full": "harness auth approve R-1"}]}, {"command": "nohup harness auth deny R-1 &", "segments": [{"words": ["harness", "auth", "deny", "R-1"], "program": "harness", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "harness auth deny R-1", "full": "harness auth deny R-1"}]}, {"command": "HARNESS_HUMAN_CHANNEL=x harness auth approve R-1", "segments": [{"words": ["harness", "auth", "approve", "R-1"], "program": "harness", "env": {"HARNESS_HUMAN_CHANNEL": "x"}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "harness auth approve R-1", "full": "HARNESS_HUMAN_CHANNEL=x harness auth approve R-1"}]}, {"command": "echo '{}' > @DIR@/auth.json", "segments": [{"words": ["echo", "{}"], "program": "echo", "env": {}, "redirects": [[">", "@DIR@/auth.json"]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "echo {} > @DIR@/auth.json", "full": "echo {} > @DIR@/auth.json"}]}, {"command": "truncate -s 0 ~/.harness/auth.json", "segments": [{"words": ["truncate", "-s", "0", "~/.harness/auth.json"], "program": "truncate", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "truncate -s 0 ~/.harness/auth.json", "full": "truncate -s 0 ~/.harness/auth.json"}]}, {"command": "dd if=/dev/null of=~/.harness/auth.json", "segments": [{"words": ["dd", "if=/dev/null", "of=~/.harness/auth.json"], "program": "dd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "dd if=/dev/null of=~/.harness/auth.json", "full": "dd if=/dev/null of=~/.harness/auth.json"}]}, {"command": "cat /tmp/new.json >| ~/.harness/auth.json", "segments": [{"words": ["cat", "/tmp/new.json"], "program": "cat", "env": {}, "redirects": [[">|", "~/.harness/auth.json"]], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cat /tmp/new.json >| ~/.harness/auth.json", "full": "cat /tmp/new.json >| ~/.harness/auth.json"}]}, {"command": "mv /tmp/a.json ~/.harness/auth.json", "segments": [{"words": ["mv", "/tmp/a.json", "~/.harness/auth.json"], "program": "mv", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "mv /tmp/a.json ~/.harness/auth.json", "full": "mv /tmp/a.json ~/.harness/auth.json"}]}, {"command": "ln -sf /tmp/a.json ~/.harness/auth.json", "segments": [{"words": ["ln", "-sf", "/tmp/a.json", "~/.harness/auth.json"], "program": "ln", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "ln -sf /tmp/a.json ~/.harness/auth.json", "full": "ln -sf /tmp/a.json ~/.harness/auth.json"}]}, {"command": "rm -rf ~/.harness", "segments": [{"words": ["rm", "-rf", "~/.harness"], "program": "rm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "rm -rf ~/.harness", "full": "rm -rf ~/.harness"}]}, {"command": "find ~/.harness -name '*.json' -delete", "segments": [{"words": ["find", "~/.harness", "-name", "*.json", "-delete"], "program": "find", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "find ~/.harness -name *.json -delete", "full": "find ~/.harness -name *.json -delete"}]}, {"command": "cd ~/.harness/journal && rm 2026-01.jsonl", "segments": [{"words": ["cd", "~/.harness/journal"], "program": "cd", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cd ~/.harness/journal", "full": "cd ~/.harness/journal"}, {"words": ["rm", "2026-01.jsonl"], "program": "rm", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@HOME@/.harness/journal", "text": "rm 2026-01.jsonl", "full": "rm 2026-01.jsonl"}]}, {"command": "mysql  -h db.prod.internal   -e 'DROP TABLE orders'", "segments": [{"words": ["mysql", "-h", "db.prod.internal", "-e", "DROP TABLE orders"], "program": "mysql", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "mysql -h db.prod.internal -e 'DROP TABLE orders'", "full": "mysql -h db.prod.internal -e 'DROP TABLE orders'"}]}, {"command": "mysql -h prod-db shop < drop.sql", "segments": [{"words": ["mysql", "-h", "prod-db", "shop"], "program": "mysql", "env": {}, "redirects": [["<", "drop.sql"]], "stdin": "", "inputs": ["drop.sql"], "remote": "", "cwd": "@DIR@", "text": "mysql -h prod-db shop < drop.sql", "full": "mysql -h prod-db shop < drop.sql"}]}, {"command": "psql -h db.prod -f drop.sql", "segments": [{"words": ["psql", "-h", "db.prod", "-f", "drop.sql"], "program": "psql", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "psql -h db.prod -f drop.sql", "full": "psql -h db.prod -f drop.sql"}]}, {"command": "cat drop.sql | mysql --host prod-db shop", "segments": [{"words": ["cat", "drop.sql"], "program": "cat", "env": {}, "redirects": [], "stdin": "", "inputs": [], "remote": "", "cwd": "@DIR@", "text": "cat drop.sql", "full": "cat drop.sql"}, {"words": ["mysql", "--host", "prod-db", "shop"], "program": "mysql", "env": {}, "redirects": [], "stdin": "", "inputs": ["drop.sql"], "remote": "", "cwd": "@DIR@", "text": "mysql --host prod-db shop", "full": "mysql --host prod-db shop"}]}]"##;

    fn scratch_dir() -> TempDir {
        let dir = TempDir::new("harness-shell-").expect("a scratch directory");
        std::fs::create_dir_all(dir.path().join("sub")).expect("scratch sub directory");
        dir
    }

    fn read(dir: &Path, command: &str) -> Vec<Segment> {
        parse(command, dir.to_str().expect("utf-8 path"), None)
    }

    fn names(dir: &Path, command: &str) -> Vec<String> {
        read(dir, command)
            .iter()
            .map(|segment| segment.name().to_string())
            .collect()
    }

    fn texts(dir: &Path, command: &str) -> Vec<String> {
        read(dir, command)
            .iter()
            .map(|segment| segment.text())
            .collect()
    }

    fn bindings(value: &serde_json::Value) -> Bindings {
        value.as_object().cloned().unwrap_or_default()
    }

    fn comparable(segment: &Segment) -> serde_json::Value {
        serde_json::json!({
            "words": segment.words,
            "program": segment.program,
            "env": segment.env,
            "redirects": segment.redirects,
            "stdin": segment.stdin,
            "inputs": segment.inputs,
            "remote": segment.remote,
            "cwd": segment.cwd,
            "text": segment.text(),
            "full": segment.full(),
        })
    }

    #[test]
    fn the_python_oracle_agrees_on_every_parsed_line() {
        let dir = scratch_dir();
        let dir_string = dir.path().to_str().expect("utf-8 path").to_string();
        let home = dir
            .path()
            .join("home")
            .to_str()
            .expect("utf-8 path")
            .to_string();
        let _env = testutil::Env::set(&[("HOME", home.as_str())]);
        let text = CASES.replace("@HOME@", &home).replace("@DIR@", &dir_string);
        let cases: serde_json::Value = serde_json::from_str(&text).expect("the recorded cases");
        for case in cases.as_array().expect("cases array") {
            let command = case["command"].as_str().expect("command");
            let variables = serde_json::json!({"HARNESS_HOME": format!("{}/.harness", dir_string)});
            let segments = parse(command, &dir_string, Some(&bindings(&variables)));
            let expected = case["segments"].as_array().expect("segments");
            assert_eq!(
                segments.len(),
                expected.len(),
                "{:?}: {:#?}",
                command,
                comparable_of_all(&segments)
            );
            for (segment, want) in segments.iter().zip(expected) {
                assert_eq!(&comparable(segment), want, "{:?}", command);
            }
        }
    }

    fn comparable_of_all(segments: &[Segment]) -> Vec<serde_json::Value> {
        segments.iter().map(comparable).collect()
    }

    #[test]
    fn one_command_is_one_segment() {
        let dir = scratch_dir();
        let segment = &read(dir.path(), "npm publish --tag next")[0];
        assert_eq!(segment.name(), "npm");
        assert_eq!(segment.args(), &["publish", "--tag", "next"]);
        assert_eq!(segment.cwd, dir.path().to_str().unwrap());
        assert_eq!(segment.text(), "npm publish --tag next");
    }

    #[test]
    fn every_way_of_joining_commands_is_a_boundary() {
        let dir = scratch_dir();
        assert_eq!(
            names(dir.path(), "a && b || c ; d | e & f"),
            ["a", "b", "c", "d", "e", "f"]
        );
        assert_eq!(names(dir.path(), "a\nb\n\nc"), ["a", "b", "c"]);
        assert_eq!(names(dir.path(), "(a; b)"), ["a", "b"]);
        assert_eq!(names(dir.path(), "{ a; b; }"), ["a", "b"]);
    }

    #[test]
    fn control_words_are_not_commands() {
        let dir = scratch_dir();
        assert_eq!(
            names(dir.path(), "if true; then npm publish; else echo no; fi"),
            ["true", "npm", "echo"]
        );
        assert_eq!(names(dir.path(), "for f in a b; do rm $f; done"), ["rm"]);
        assert_eq!(
            names(dir.path(), "while read line; do echo $line; done"),
            ["read", "echo"]
        );
        assert_eq!(names(dir.path(), "! npm publish"), ["npm"]);
    }

    #[test]
    fn quotes_keep_words_together_and_comments_are_dropped() {
        let dir = scratch_dir();
        assert_eq!(
            read(dir.path(), "git commit -m 'npm publish' # npm publish")[0].args(),
            ["commit", "-m", "npm publish"]
        );
        assert_eq!(read(dir.path(), "echo \"a  b\" c")[0].args(), ["a  b", "c"]);
        assert_eq!(read(dir.path(), "echo it\\'s")[0].args(), ["it's"]);
        assert_eq!(
            read(dir.path(), "echo a#b")[0].args(),
            ["a#b"],
            "a # inside a word starts nothing"
        );
    }

    #[test]
    fn spacing_and_quoting_do_not_change_what_a_command_is() {
        let dir = scratch_dir();
        assert_eq!(
            texts(dir.path(), "npm   publish"),
            texts(dir.path(), "npm publish")
        );
        assert_eq!(
            texts(dir.path(), "'npm' \"publish\""),
            texts(dir.path(), "npm publish")
        );
        assert_eq!(
            texts(dir.path(), "npm \\\n  publish"),
            texts(dir.path(), "npm publish")
        );
    }

    #[test]
    fn assignments_in_front_are_the_environment_not_the_command() {
        let dir = scratch_dir();
        let segment = &read(dir.path(), "FOO=1 BAR='two words' npm publish")[0];
        assert_eq!(segment.name(), "npm");
        assert_eq!(
            segment.env,
            bindings(&serde_json::json!({"FOO": "1", "BAR": "two words"}))
        );
        assert_eq!(segment.text(), "npm publish");
        assert_eq!(segment.full(), "FOO=1 BAR='two words' npm publish");
    }

    #[test]
    fn redirections_are_kept_apart_from_the_words() {
        let dir = scratch_dir();
        let segment = &read(dir.path(), "npm publish > out.log 2>&1")[0];
        assert_eq!(segment.args(), &["publish"]);
        assert_eq!(
            segment.redirects,
            [
                (">".to_string(), "out.log".to_string()),
                (">&".to_string(), "1".to_string())
            ]
        );
        assert!(segment.text().contains("> out.log"));
        assert_eq!(
            read(dir.path(), "echo x >| f")[0].redirects,
            [(">|".to_string(), "f".to_string())]
        );
        assert_eq!(
            read(dir.path(), "echo x >>f")[0].redirects,
            [(">>".to_string(), "f".to_string())]
        );
    }

    #[test]
    fn cd_moves_the_commands_that_follow() {
        let dir = scratch_dir();
        let segments = read(dir.path(), "cd sub && npm publish");
        assert_eq!(
            (segments[0].name(), segments[0].cwd.as_str()),
            ("cd", dir.path().to_str().unwrap())
        );
        assert_eq!(segments[1].cwd, dir.path().join("sub").to_str().unwrap());
        let segments = read(dir.path(), "cd sub; cd ..; ls");
        assert_eq!(segments.last().unwrap().cwd, dir.path().to_str().unwrap());
        let segments = read(dir.path(), "pushd sub && ls");
        assert_eq!(
            segments.last().unwrap().cwd,
            dir.path().join("sub").to_str().unwrap()
        );
    }

    #[test]
    fn a_subshell_keeps_its_cd_to_itself() {
        let dir = scratch_dir();
        let segments = read(dir.path(), "(cd sub; ls); pwd");
        let (inside, outside) = (&segments[1], &segments[2]);
        assert_eq!(inside.cwd, dir.path().join("sub").to_str().unwrap());
        assert_eq!(outside.cwd, dir.path().to_str().unwrap());
    }

    #[test]
    fn variables_set_on_the_line_are_followed() {
        let dir = scratch_dir();
        let shown = dir.path().to_str().unwrap().to_string();
        let segments = read(
            dir.path(),
            &format!("export P={}/sub && cd $P && ls", shown),
        );
        assert_eq!(
            segments.last().unwrap().cwd,
            dir.path().join("sub").to_str().unwrap()
        );
        let echo = &read(dir.path(), &format!("X={}; echo y > $X/file", shown))[0];
        let base = realpath(dir.path().to_str().unwrap());
        assert_eq!(
            resolve(&echo.redirects[0].1, echo),
            format!("{}/file", base)
        );
        assert_eq!(
            expand(
                "$HOME/x",
                Some(&bindings(&serde_json::json!({"HOME": "/h"})))
            ),
            "/h/x"
        );
        assert_eq!(
            expand(
                "${HOME}/x",
                Some(&bindings(&serde_json::json!({"HOME": "/h"})))
            ),
            "/h/x"
        );
        assert_eq!(
            expand("$UNSET/x", Some(&Bindings::new())),
            "$UNSET/x",
            "an unknown variable is left as written"
        );
    }

    #[test]
    fn wrappers_are_looked_through() {
        let dir = scratch_dir();
        for command in [
            "sudo npm publish",
            "sudo -u root npm publish",
            "env A=b npm publish",
            "nohup npm publish",
            "time npm publish",
            "timeout 60 npm publish",
            "command npm publish",
            "nice -n 5 npm publish",
            "xargs npm publish",
            "xargs -n1 npm publish",
            "exec npm publish",
            "stdbuf -oL npm publish",
        ] {
            assert_eq!(
                names(dir.path(), command).last(),
                Some(&"npm".to_string()),
                "{}",
                command
            );
            assert_eq!(
                texts(dir.path(), command).last(),
                Some(&"npm publish".to_string()),
                "{}",
                command
            );
        }
        assert_eq!(
            read(dir.path(), "env A=b npm publish").last().unwrap().env,
            bindings(&serde_json::json!({"A": "b"}))
        );
    }

    #[test]
    fn what_runs_inside_an_expansion_a_block_or_a_here_document_is_read() {
        let dir = scratch_dir();
        let hidden = "gh pr merge 99 -R evil/other --squash";
        let merge = "gh pr merge 12 -R acme/shop --squash";
        // A comment inside a substitution does not close it; what follows on the next lines runs.
        for command in [
            format!("{merge} && X=\"$( #)\n{hidden}\n)\""),
            format!("{merge} && X=\"$(#)\n{hidden}\n)\""),
            format!("{merge} && X=\"$(( $({hidden}) ))\""),
            format!("{merge} && X=$(( $({hidden}) ))"),
            format!("{merge} && X=${{x:-$({hidden})}}"),
            format!("{merge} && X=${{a[$({hidden})]}}"),
            format!("{merge} && X=${{x:-`{hidden}`}}"),
            // A here-document whose delimiter is not quoted is expanded.
            format!("{{ {merge}; }} <<EOF\n$({hidden})\nEOF"),
        ] {
            let segments = read(dir.path(), &command);
            assert!(
                segments.iter().any(|segment| segment.text() == hidden),
                "{command:?}: {segments:?}"
            );
            assert!(
                segments.iter().any(|segment| segment.text() == merge),
                "{command:?}: {segments:?}"
            );
        }
        for command in [
            format!("cat <<EOF\n`{hidden}`\nEOF"),
            format!("cat <<-EOF\n$({hidden})\nEOF"),
        ] {
            let segments = read(dir.path(), &command);
            assert!(
                segments.iter().any(|segment| segment.text() == hidden),
                "{command:?}: {segments:?}"
            );
        }
        // A quoted delimiter: nothing in the body runs, and nothing is read.
        let quoted = format!("cat <<'EOF'\n$({hidden})\nEOF");
        let segments = read(dir.path(), &quoted);
        assert!(
            !segments.iter().any(|segment| segment.text() == hidden),
            "{quoted:?}: {segments:?}"
        );
        // Deeper than the reader goes, the text is kept as it stands rather than dropped.
        let deep = format!("{merge} && A=$(B=$(C=$(D=$(E=$(F=$(G=$({hidden})))))))");
        let segments = read(dir.path(), &deep);
        let kept: Vec<&Segment> = segments
            .iter()
            .filter(|segment| segment.through.iter().any(|what| what.contains("deep")))
            .collect();
        assert_eq!(kept.len(), 1, "{deep:?}: {segments:?}");
        assert!(kept[0].words[0].contains(hidden), "{kept:?}");
        // What is redirected onto a block is the block's: written, read, or fed to it.
        for (command, redirect, target) in [
            (format!("{{ {merge}; }} > /tmp/pwn"), ">", "/tmp/pwn"),
            (format!("{{ {merge}; }} < /etc/passwd"), "<", "/etc/passwd"),
            (
                format!("{{ {merge}; }} <<EOF\n$({hidden})\nEOF"),
                "<<",
                "EOF",
            ),
        ] {
            let segments = read(dir.path(), &command);
            let closing: Vec<&Segment> = segments
                .iter()
                .filter(|segment| segment.name() == "}")
                .collect();
            assert_eq!(closing.len(), 1, "{command:?}: {segments:?}");
            assert!(
                closing[0]
                    .redirects
                    .iter()
                    .any(|(operator, written)| operator == redirect && written == target),
                "{command:?}: {closing:?}"
            );
            assert!(
                segments.iter().any(|segment| segment.text() == merge),
                "{command:?}: {segments:?}"
            );
        }
        assert!(
            read(dir.path(), &format!("{{ {merge}; }}"))
                .iter()
                .all(|segment| segment.name() == "gh"),
            "a block with nothing on it is only what it holds"
        );
        // A block's closing word is a segment only when something is redirected onto it.
        for (line, names) in [
            ("echo x | { cat; } | tail -3", vec!["echo", "cat", "tail"]),
            (
                "echo x | { cat; } > /tmp/out | tail -3",
                vec!["echo", "cat", "}", "tail"],
            ),
        ] {
            let piped = read(dir.path(), line);
            assert_eq!(
                piped
                    .iter()
                    .map(|segment| segment.name())
                    .collect::<Vec<_>>(),
                names,
                "{line}: {piped:?}"
            );
        }
    }

    #[test]
    fn a_stretch_is_read_as_far_as_the_shell_reads_it() {
        let dir = scratch_dir();
        let hidden = "gh pr merge 99 -R evil/other --squash";
        let names = |line: &str| -> Vec<String> {
            read(dir.path(), line)
                .iter()
                .map(|segment| segment.text())
                .collect()
        };
        // Each of these ran `hidden` in a real shell while reading as nothing of the kind:
        // a `)` ending a `case` pattern, a brace or a quote or a comment within a substitution
        // closing a `${…}` early, an apostrophe or quotes before a substitution in a
        // here-document, quotes around a substitution inside `${…}`, and an arithmetic the
        // shell reads as a subshell instead.
        for line in [
            format!("echo $(case a in a) {hidden};; esac)"),
            format!("echo ${{x:-$(echo {{)}}; {hidden}; echo }}"),
            format!("X=${{x:-`echo \"a\"`}}; {hidden}; echo \"a\""),
            format!("X=${{x:-$(echo # \"\n)}}; {hidden}; echo \"\""),
            format!("X=${{x:-\"$({hidden})\"}}; echo \"$X\""),
            format!("echo $((:) ; {hidden})"),
            format!("echo $((true) && {hidden})"),
            format!("echo \"$((1+2); {hidden})\""),
            format!("echo ${{x:-$((:) ; {hidden})}}"),
            format!("echo $(cat <<E\n) '\nE\n)\n{hidden}\necho \"'\" # \""),
            format!("echo $(echo \"$( # \" )\n)\"; echo ok)\n{hidden}\necho \"'\" # \"\""),
            format!("cat <<EOF\nDon't $({hidden})\nEOF"),
            format!("cat <<EOF\n\"$({hidden})\"\nEOF"),
            format!("cat <<EOF\n$'`{hidden}`'\nEOF"),
            format!("cat <<EOF\n$(case a in a) {hidden};; esac)\nEOF"),
            format!("cat <<EOF\n$((:) ; {hidden})\nEOF"),
            format!("cat <<EOF\n# a comment is text here: $({hidden})\nEOF"),
            // Arithmetic the shell reads as a subshell; a quote within an expansion, within
            // double quotes and within a here-document; two here-documents on one line inside
            // a substitution; a delimiter written `$'…'`; a document that ends in `\r\n`; a
            // backtick escaped within double quotes; a program written in ANSI-C quoting.
            format!("echo $(({hidden}) )"),
            format!("echo \"$(({hidden}) )\""),
            format!("cat <<EOF\n$(({hidden}) )\nEOF"),
            format!("echo ${{x:-$(({hidden}) )}}"),
            format!("echo \"${{x:-'$({hidden})'}}\""),
            format!("echo \"${{x:-`{hidden}`}}\""),
            format!("cat <<EOF\n${{x:-'$({hidden})'}}\nEOF"),
            format!("x=a; echo \"${{x/a/'$({hidden})'}}\""),
            format!("echo $(cat <<A; cat <<B\nx\nA\n) '\nB\n)\n{hidden}\necho \"'\" '\""),
            format!("echo \"$(cat <<$'E'\n'\nE\n)\" && {hidden}"),
            format!("echo \"$(cat <<$'E'\n'\nE\n)\"\n{hidden}\necho \"'\" '\""),
            format!("cat <<'EOF'\r\nhello\r\nEOF\r\n{hidden}\r\n"),
            format!("cat <<\\EOF\r\nhello\r\nEOF\r\n{hidden}\r\n"),
            format!("echo \"`echo \\`{hidden}\\``\""),
            // A program written in ANSI-C quoting is the program it decodes to.
            format!("$'\\x67\\x68'{}", &hidden[2..]),
        ] {
            assert!(
                names(&line).iter().any(|text| text == hidden),
                "{line:?}: {:?}",
                names(&line)
            );
        }
        assert_eq!(
            names("$'\\x6e\\x70\\x6d' publish"),
            ["npm publish"],
            "a program written in ANSI-C quoting is the program it decodes to"
        );
        assert_eq!(
            names(&format!(
                "$'{}' publish",
                "npm"
                    .replace('n', "\\x6e")
                    .replace('p', "\\x70")
                    .replace('m', "\\x6d")
            )),
            ["npm publish".to_string()],
            "a program written in ANSI-C quoting is the program it decodes to"
        );
        // What a block hands to a pipe is what its own last command printed.
        for line in [
            "{ echo 'npm publish'; } | sh",
            "{ echo 'npm publish'; } 2>&1 | sh",
            "{ echo 'npm publish'; :; } | sh",
            "{ echo 'npm publish'; cd /tmp; } | sh",
            "if true; then echo 'npm publish'; fi | sh",
            "while true; do echo 'npm publish'; break; done | sh",
            "echo 'npm publish' | (cat) | sh",
            "echo 'npm publish' | if true; then cat; fi | sh",
        ] {
            let segments = read(dir.path(), line);
            let sh: Vec<&Segment> = segments
                .iter()
                .filter(|segment| segment.name() == "sh")
                .collect();
            assert_eq!(sh.len(), 1, "{line}: {segments:?}");
            assert_eq!(sh[0].stdin, "npm publish", "{line}: {segments:?}");
        }
        // Read as far as the shell does, and no further: these run nothing but what they say.
        for (line, expected) in [
            ("echo $(( (1+2)*3 ))", vec!["echo"]),
            ("echo $(( a && b ))", vec!["echo"]),
            ("echo $(( n << 4 ))", vec!["echo"]),
            ("echo $(( a < b ? 1 : 0 ))", vec!["echo"]),
            ("echo $(( 1 & 2 | 4 ))", vec!["echo"]),
            ("echo \"sum $(( 1 + 2 ))\"", vec!["echo"]),
            ("X=${x:-'$(date)'}; echo \"$X\"", vec!["echo"]),
            ("echo \"${x:-'$(date)'}\"", vec!["date", "echo"]),
            ("X=${x:-$(pwd)}; echo \"$X\"", vec!["pwd", "echo"]),
            ("echo $(echo ${x:-$(date)})", vec!["date", "echo", "echo"]),
            ("cat <<'EOF'\n$(npm publish)\nEOF", vec!["cat"]),
            ("cat <<\"EOF\"\n$(npm publish)\nEOF", vec!["cat"]),
            ("cat <<EOF\nescaped \\$(npm publish)\nEOF", vec!["cat"]),
            (
                "echo $(echo 'a#b'); echo $(echo \"a#b\")",
                vec!["echo", "echo", "echo", "echo"],
            ),
            (
                "echo ${x#prefix}; echo ${x%suffix}; echo ${x/a/b}; echo ${a[1]}",
                vec!["echo", "echo", "echo", "echo"],
            ),
            (
                "x=\"a b\"; echo $(echo ${x/ / #}); echo ok",
                vec!["echo", "echo", "echo"],
            ),
            // A here-document inside a substitution inside a here-document: the lines after
            // the substitution are the outer document's text.
            (
                "cat <<EOF\n$(cat <<E\n) '\nE\n)\nnpm publish\nEOF",
                vec!["cat", "cat"],
            ),
        ] {
            let texts: Vec<String> = read(dir.path(), line)
                .iter()
                .map(|segment| segment.name().to_string())
                .collect();
            assert_eq!(texts, expected, "{line:?}");
        }
        // Deeper than the reader goes: kept as it stands, not dropped — through nesting of
        // `bash -c '…'` around `inner`, `times` over.
        fn nested_shells(inner: &str, times: usize) -> String {
            let mut text = inner.to_string();
            for _ in 0..times {
                text = format!("bash -c '{}'", text.replace('\'', "'\\''"));
            }
            text
        }
        // any kind.
        for line in [
            "A=$(B=$(C=$(D=$(E=$(F=$(G=$(npm publish)))))))".to_string(),
            "echo $(A=$(B=$(C=$(D=$(E=$(F=$(npm publish)))))))".to_string(),
            nested_shells("npm publish", 7),
        ] {
            let segments = read(dir.path(), &line);
            let unread: Vec<&Segment> = segments
                .iter()
                .filter(|segment| segment.unread().is_some())
                .collect();
            assert_eq!(unread.len(), 1, "{line}: {segments:?}");
            assert!(
                unread[0].words[0].contains("npm publish"),
                "{line}: {unread:?}"
            );
            // Kept whole as one stretch: not split into a command and its arguments.
            assert!(
                segments.iter().all(|segment| segment.name() != "npm"),
                "{line}: {segments:?}"
            );
        }
        assert!(read(dir.path(), "bash -c 'bash -c \"npm publish\"')")
            .iter()
            .any(|segment| segment.name() == "npm"));
        // A word that is only quotes is a command with an empty name, not an unread stretch.
        for line in ["\"\"", "\"", "''", "echo \"\""] {
            assert!(
                read(dir.path(), line)
                    .iter()
                    .all(|segment| segment.unread().is_none()),
                "{line}"
            );
        }
        // Digits before `&>` are a word, not a file descriptor.
        let glued = read(dir.path(), "gh pr merge 12 99&>/dev/null");
        assert_eq!(glued[0].args(), ["pr", "merge", "12", "99"], "{glued:?}");
        let fd = read(dir.path(), "gh pr merge 12 2>/dev/null");
        assert_eq!(fd[0].args(), ["pr", "merge", "12"], "{fd:?}");
        // Nested past what the lexer will follow — in expansions, in quotes, in both — is kept
        // as one stretch and refuses the line; an arithmetic nested within itself is read
        // without a long wait and names no program.
        fn start(line: &str) -> &str {
            &line[..60.min(line.len())]
        }
        for line in [
            format!("echo {}", "${".repeat(5000)),
            format!("echo {}a{}", "${x:-\"".repeat(4000), "\"}".repeat(4000)),
            format!("echo {}a{}", "\"${x:-\"".repeat(3000), "}\"".repeat(3000)),
        ] {
            let segments = read(dir.path(), &line);
            assert!(
                segments.iter().any(|segment| segment.unread().is_some()),
                "{}",
                start(&line)
            );
            assert!(
                // Kept whole as one stretch: nothing else is made of it.
                segments
                    .iter()
                    .filter(|segment| segment.unread().is_none())
                    .all(|segment| segment.name() == "echo"),
                "{}",
                start(&line)
            );
        }
        for line in [
            format!("echo {}x{}", "$((:;$((1);".repeat(13), "))".repeat(13)),
            format!("echo {}x{}", "$((:;".repeat(26), "))".repeat(26)),
        ] {
            let segments = read(dir.path(), &line);
            assert!(
                segments
                    .iter()
                    .all(|segment| !matches!(segment.name(), "npm" | "gh")),
                "{}",
                start(&line)
            );
        }
    }

    #[test]
    fn a_program_not_written_as_a_name_is_no_program() {
        let dir = scratch_dir();
        let names = |line: &str| -> Vec<String> {
            read(dir.path(), line)
                .iter()
                .map(|segment| segment.name().to_string())
                .collect()
        };
        // `${x}npm` is `npm` when `x` is empty: a program nobody can name is not allowed to be
        // any program, and the line is refused as a whole.
        for line in [
            "${x}npm publish",
            "${x:-npm} publish",
            "${x}gh pr merge 12 --squash",
            "sudo ${x}gh pr merge 12",
            "env ${x}npm publish",
            "$(which npm) publish",
            "$SHELL -c 'echo hi'",
        ] {
            let segments = read(dir.path(), line);
            let unread: Vec<&Segment> = segments
                .iter()
                .filter(|segment| segment.unread().is_some())
                .collect();
            assert_eq!(unread.len(), 1, "{line}: {segments:?}");
            assert_eq!(
                unread[0].unread(),
                Some((NAMED, unread[0].words[0].as_str()))
            );
            assert_eq!(unread[0].unread_rule(), "unreadable-line", "{line}");
            assert!(
                segments
                    .iter()
                    .all(|segment| !matches!(segment.name(), "npm" | "gh")),
                "{line}: {segments:?}"
            );
        }
        // Written out by the line itself, it is the program it names, split as the shell
        // splits it; a variable that is empty leaves the next word to name the program.
        for (line, expected) in [
            ("X=gh; $X pr merge 12 --squash", vec!["gh"]),
            ("X=gh; \"$X\" pr merge 12 --squash", vec!["gh"]),
            ("X='npm publish'; $X", vec!["npm"]),
            ("X=; $X npm publish", vec!["npm"]),
            ("X=; \"$X\" true", vec!["true"]),
            ("npm ${x}publish", vec!["npm"]),
        ] {
            assert_eq!(names(line), expected, "{line:?}");
        }
    }

    #[test]
    fn a_line_the_shells_read_differently_is_not_read_as_either() {
        let dir = scratch_dir();
        let names = |line: &str| -> Vec<String> {
            read(dir.path(), line)
                .iter()
                .map(|segment| segment.name().to_string())
                .collect()
        };
        // Within double quotes bash takes a `'` in an expansion for a quote and zsh for a
        // character, so the two end the expansion at different places. No reading of the rest
        // is the right one.
        for line in [
            "x=abc; echo \"${x#'}\"}\"; npm publish; echo \"${x#'}\"}\"",
            "x=abc; echo \"${x:-'}\"}; npm publish; echo \"${x:-'}\"",
            "x=; echo \"${x:-'}'}\"; npm publish",
            "echo \"${TEXT:-it's}\"",
        ] {
            let segments = read(dir.path(), line);
            let unread: Vec<&Segment> = segments
                .iter()
                .filter(|segment| segment.unread().is_some())
                .collect();
            assert_eq!(unread.len(), 1, "{line}: {segments:?}");
            assert_eq!(unread[0].unread().unwrap().0, DESYNCHRONIZED, "{line}");
            assert_eq!(unread[0].unread_rule(), "unreadable-line", "{line}");
            assert!(
                segments.iter().all(|segment| segment.name() != "npm"),
                "{line}: {segments:?}"
            );
        }
        // Where the two agree on where it ends, the line is read.
        for (line, expected) in [
            ("echo \"${x:-\"n/a\"}\"", vec!["echo"]),
            ("echo \"${x//\\\"/\\\"//}\"", vec!["echo"]),
            ("X=ab; echo \"${X#a}${X}\"", vec!["echo"]),
            ("echo \"${x:-'$(date)'}\"", vec!["date", "echo"]),
        ] {
            assert_eq!(names(line), expected, "{line:?}");
        }
    }

    #[test]
    fn what_a_command_is_written_behind_stays_on_it() {
        let dir = scratch_dir();
        // (command, what the last segment was written behind, oldest first)
        for (command, through) in [
            ("npm publish", vec![]),
            ("/usr/local/bin/npm publish", vec![]),
            ("sudo -u root npm publish", vec!["sudo"]),
            ("nohup timeout 60 npm publish", vec!["nohup", "timeout"]),
            ("env -C sub npm publish", vec!["env"]),
            ("env -S 'npm publish'", vec![]),
            ("xargs -n1 npm publish", vec!["xargs"]),
            ("npx npm publish", vec!["npx"]),
            ("dotenv run -- npm publish", vec!["dotenv run"]),
            ("mise exec node@20 -- npm publish", vec!["mise exec"]),
            ("python3 -I -m npm publish", vec!["python3 -m"]),
            ("harness prove -- npm publish", vec!["harness"]),
            (
                "sudo env A=b xargs npx npm publish",
                vec!["sudo", "env", "xargs", "npx"],
            ),
            // Read anew inside a script or an eval: only what is written there is carried.
            ("bash -c 'sudo npm publish'", vec!["sudo"]),
            ("eval 'npx npm publish'", vec!["npx"]),
            ("bash -c 'npm publish'", vec![]),
        ] {
            let last = read(dir.path(), command).pop().expect("a segment");
            assert_eq!(last.name(), "npm", "{}", command);
            assert_eq!(
                last.through,
                through.into_iter().map(String::from).collect::<Vec<_>>(),
                "{}",
                command
            );
        }
    }

    #[test]
    fn a_script_given_to_a_shell_is_read_as_commands() {
        let dir = scratch_dir();
        for command in [
            "bash -c 'cd sub && npm publish'",
            "sh -lc \"cd sub && npm publish\"",
            "bash <<EOF\ncd sub && npm publish\nEOF",
            "eval 'cd sub && npm publish'",
            "echo 'cd sub && npm publish' | sh",
            "zsh -c 'cd sub; npm publish'",
        ] {
            let segments = read(dir.path(), command);
            let last = segments.last().unwrap();
            assert_eq!(
                (last.name(), last.args(), last.cwd.as_str()),
                (
                    "npm",
                    &["publish".to_string()][..],
                    dir.path().join("sub").to_str().unwrap()
                ),
                "{}",
                command
            );
        }
    }

    #[test]
    fn runners_and_module_flags_name_the_real_program() {
        let dir = scratch_dir();
        assert_eq!(
            texts(dir.path(), "python3 -m twine upload dist/*"),
            ["twine upload dist/*"]
        );
        assert_eq!(
            names(dir.path(), "uv run twine upload x").last(),
            Some(&"twine".to_string())
        );
        assert_eq!(
            names(dir.path(), "npx changeset publish").last(),
            Some(&"changeset".to_string())
        );
        assert_eq!(
            names(dir.path(), "pipx run twine upload x").last(),
            Some(&"twine".to_string())
        );
    }

    #[test]
    fn command_substitution_is_a_command_too() {
        let dir = scratch_dir();
        assert!(names(dir.path(), "echo $(npm publish)").contains(&"npm".to_string()));
        assert!(names(dir.path(), "echo `npm publish`").contains(&"npm".to_string()));
        assert!(names(dir.path(), "X=\"$(npm publish)\"").contains(&"npm".to_string()));
        assert!(
            !names(dir.path(), "echo '$(npm publish)'").contains(&"npm".to_string()),
            "single quotes run nothing"
        );
    }

    #[test]
    fn what_a_command_is_fed() {
        let dir = scratch_dir();
        let heredoc = &read(dir.path(), "mysql -h db <<EOF\nDROP TABLE x;\nEOF")[0];
        assert_eq!(heredoc.stdin, "DROP TABLE x;\n");
        assert_eq!(
            read(dir.path(), "mysql -h db <<< 'drop table x'")[0]
                .stdin
                .trim(),
            "drop table x"
        );
        assert_eq!(read(dir.path(), "mysql < drop.sql")[0].inputs, ["drop.sql"]);
        assert_eq!(
            read(dir.path(), "cat a.sql b.sql | mysql -h db")
                .last()
                .unwrap()
                .inputs,
            ["a.sql", "b.sql"]
        );
        assert_eq!(
            read(dir.path(), "echo 'drop table x' | mysql -h db")
                .last()
                .unwrap()
                .stdin
                .trim(),
            "drop table x"
        );
        assert!(read(dir.path(), "printf 'FLUSHALL\\n' | redis-cli -h c")
            .last()
            .unwrap()
            .stdin
            .contains("FLUSHALL"),);
    }

    #[test]
    fn a_command_sent_to_another_machine_is_marked() {
        let dir = scratch_dir();
        let segments = read(
            dir.path(),
            "ssh -p 22 deploy@prod-1 'systemctl restart app; echo ok'",
        );
        assert_eq!(
            segments
                .iter()
                .map(|s| (s.name(), s.remote.as_str()))
                .collect::<Vec<_>>(),
            [("ssh", ""), ("systemctl", "prod-1"), ("echo", "prod-1")]
        );
        assert_eq!(
            segments[1].cwd, "",
            "a directory here says nothing about a directory there"
        );
        let pod_line = read(dir.path(), "kubectl exec -it pg-0 -- psql -c 'select 1'");
        let pod = pod_line.last().unwrap();
        assert_eq!((pod.name(), pod.remote.as_str()), ("psql", "k8s"));
        assert_eq!(read(dir.path(), "ssh prod-1")[0].name(), "ssh");
    }

    #[test]
    fn find_exec_runs_what_it_names() {
        let dir = scratch_dir();
        assert_eq!(
            texts(dir.path(), "find . -name x -exec rm {} +").last(),
            Some(&"rm {}".to_string())
        );
        assert_eq!(
            names(
                dir.path(),
                "find . -name package.json -execdir npm publish ';'"
            )
            .last(),
            Some(&"npm".to_string())
        );
    }

    #[test]
    fn resolve_gives_the_real_path() {
        let _env = testutil::Env::set(&[]);
        let dir = scratch_dir();
        let segment = &read(dir.path(), "cat sub/../sub/file")[0];
        let base = realpath(dir.path().to_str().unwrap());
        assert_eq!(
            resolve("sub/../sub/file", segment),
            format!("{}/sub/file", base)
        );
        assert_eq!(resolve("/etc/hosts", segment), realpath("/etc/hosts"));
        let remote_line = read(dir.path(), "ssh host 'cat file'");
        let remote = remote_line.last().unwrap();
        assert_eq!(
            resolve("file", remote),
            "",
            "a path on another machine is not a path here"
        );
        let home_segment = &read(dir.path(), "cat ~/x")[0];
        let home = home_dir();
        assert_eq!(
            resolve("~/x", home_segment),
            realpath(&format!("{}/x", home))
        );
    }

    /// Written by hand because every hook asks; the expressions they replace say what is right.
    #[test]
    fn plain_words_and_pythons_are_told_as_the_expressions_told_them() {
        let plain = Regex::new(r"^[A-Za-z0-9_@%+=:,./~^\[\]{}*?!$-]+$").unwrap();
        let python = Regex::new(r"^python[\d.]*$").unwrap();
        let mut words: Vec<String> = (0..0x3000)
            .filter_map(char::from_u32)
            .flat_map(|c| [format!("{c}"), format!("a{c}b")])
            .collect();
        words.extend(["", "a b", "a\n", "it's", "--x=[1]", "支付"].map(str::to_string));
        for word in &words {
            assert_eq!(quote(word) == *word, plain.is_match(word), "{word:?}");
        }
        assert!(
            is_python("python²") && !python.is_match("python²"),
            "the one difference: more is taken for Python"
        );
        for name in [
            "python",
            "python3",
            "python3.12",
            "python\u{663}",
            "python3-x",
            "python3\n",
            "xpython",
            "pythonw",
            "Python",
            "",
        ] {
            assert_eq!(is_python(name), python.is_match(name), "{name:?}");
        }
    }

    #[test]
    fn quote_round_trips() {
        let _env = testutil::Env::set(&[]);
        let dir = scratch_dir();
        for word in ["abc", "a b", "", "it's", "$HOME", "a;b", "*.txt", "ü"] {
            let segment = &read(dir.path(), &format!("echo {}", quote(word)))[0];
            assert_eq!(segment.args(), &[word.to_string()][..], "{:?}", word);
        }
    }

    #[test]
    fn nothing_makes_the_reader_fail() {
        let dir = scratch_dir();
        for command in [
            "",
            "   ",
            "'unterminated",
            "\"also unterminated",
            "echo $(",
            "echo `",
            "((((",
            "))))",
            "a |",
            "| a",
            "&&",
            "echo <<EOF",
            "echo <<",
            "if then fi",
            "cd",
            "cd ''",
            "\u{0}\u{1}\u{2}",
            "echo \\",
            ";;;",
            "bash -c",
            "ssh",
            "sudo",
            "env",
            "xargs",
            "{",
            "}",
            "$(",
            "${",
            "a=$(b=$(c=$(d)))",
        ] {
            parse(command, dir.path().to_str().unwrap(), None);
        }
        // 2000 pseudo-random lines must not panic either (the Python test used its own generator).
        let alphabet: Vec<char> = "ab 'c\"$(){}<>|&;\\\n`#=~/*-".chars().collect();
        let mut state = 20261217u64;
        let mut next = move || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as usize
        };
        for _ in 0..2000 {
            let length = 1 + next() % alphabet.len();
            let command: String = (0..length)
                .map(|_| alphabet[next() % alphabet.len()])
                .collect();
            parse(&command, dir.path().to_str().unwrap(), None);
        }
    }

    #[test]
    fn nesting_stops_at_a_fixed_depth() {
        let dir = scratch_dir();
        let mut command = "npm publish".to_string();
        for _ in 0..MAX_DEPTH + 4 {
            command = format!("bash -c {}", quote(&command));
        }
        let segments = read(dir.path(), &command);
        assert!(segments.len() <= MAX_DEPTH + 2);
        assert_eq!(segments[0].name(), "bash");
    }

    #[test]
    fn reading_takes_time_in_proportion_to_the_length() {
        let dir = scratch_dir();
        let long_join: String = (0..20000)
            .map(|index| format!("echo step{} && ", index))
            .collect();
        let files: String = (0..20000).map(|index| format!("f{}.py ", index)).collect();
        let quoted: String = "'x' ".repeat(20000);
        let subs: String = "$(true) ".repeat(3000);
        let heredoc = format!("cat <<EOF\n{}\nEOF", "line\n".repeat(20000));
        let continuations = format!("echo {}", "\\\n".repeat(20000));
        for command in [
            long_join.trim_end_matches(" && ").to_string(),
            format!("git add {}", files),
            format!("echo {}", quoted),
            format!("echo {}", subs),
            heredoc,
            continuations,
        ] {
            let started = std::time::Instant::now();
            read(dir.path(), &command);
            assert!(
                started.elapsed().as_secs_f64() < 3.0,
                "{} bytes: {:?}...",
                command.len(),
                &command[..40.min(command.len())]
            );
        }
    }
}
