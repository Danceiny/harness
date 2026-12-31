//! The words must match the product. Every `harness …` the shipped text names — in a span of
//! backticks, or on a line of a shell block — is a command of the binary with those options; every
//! link between documents resolves; no machine's path and no person's address ships; no changelog
//! entry is listed twice or in both languages unequally; and what every session loads stays within
//! its budget.
//!
//! The command line the mentions are held to is `rust/command-line.txt`, which the binary's own
//! tests keep equal to its grammar. The playbooks, the templates and the help are asked of the
//! binary itself, in a home of the test's own.

use fancy_regex::Regex;
use harness::cli::command_line_text;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

fn pattern(text: &'static str) -> &'static Regex {
    static LOCK: OnceLock<std::sync::Mutex<Vec<&'static Regex>>> = OnceLock::new();
    let patterns = LOCK.get_or_init(|| std::sync::Mutex::new(Vec::new()));
    let mut patterns = patterns
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for known in patterns.iter() {
        if known.as_str() == text {
            return known;
        }
    }
    // Leak: a pattern lives for as long as the test binary does.
    let regex: &'static Regex = Box::leak(Box::new(Regex::new(text).expect("a static pattern")));
    patterns.push(regex);
    regex
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the checkout above rust/")
        .to_path_buf()
}

const TEXT_SUFFIXES: [&str; 6] = [".md", ".toml", ".sh", ".json", ".yml", ".yaml"];
const SKIP_DIRS: [&str; 11] = [
    ".git",
    "tests",
    // The Python the binary was ported from, kept to be compared with: not documentation.
    "legacy",
    "__pycache__",
    "build",
    "dist",
    "target",
    "node_modules",
    ".harness",
    ".claude",
    // Other checkouts of this repository, not the text this tree ships.
    ".worktrees",
];

// What the agent reads in every session, in every repository. Growth here is paid for on every
// turn by every user, so it is a deliberate act: raise the number in the same change, and say why.
const ALWAYS_LOADED_BUDGET: [(&str, usize); 2] = [
    ("rust/data/contract.md", 3200),
    ("rust/data/skill/SKILL.md", 7300), /* 300 for two lines: users are being harmed; somebody else decides */
];
const ON_DEMAND_PAGE_BUDGET: usize = 6000; // one playbook, read when the work calls for it

fn read(path: &Path) -> String {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {}", path.display(), e));
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Every text the repository ships: by its suffix, outside what is built or kept local.
fn shipped_files() -> Vec<PathBuf> {
    let mut found = Vec::new();
    walk(&root(), &mut found);
    found.sort();
    found
}

fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        // A symlinked directory is not walked: it leads somewhere that is walked already.
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_dir {
            if !SKIP_DIRS.contains(&name.as_ref()) {
                walk(&path, found);
            }
        } else if path.is_file() && TEXT_SUFFIXES.iter().any(|suffix| name.ends_with(suffix)) {
            found.push(path);
        }
    }
}

fn relative(path: &Path) -> String {
    path.strip_prefix(root())
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// The line a byte offset of `text` is on.
fn line_of(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

// --- the command line ------------------------------------------------------------------------

#[derive(Default)]
struct CommandLine {
    options: BTreeSet<String>,
    actions: BTreeMap<String, CommandLine>,
}

impl CommandLine {
    fn at(&mut self, path: &str) -> &mut CommandLine {
        let mut node = self;
        for word in path.split(' ') {
            if !word.is_empty() {
                node = node.actions.entry(word.to_string()).or_default();
            }
        }
        node
    }
}

/// The binary's command line, as `rust/command-line.txt` states it: a path, a tab, its options.
fn product_command_line() -> CommandLine {
    let mut root = CommandLine::default();
    for line in command_line_text().lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (path, options) = line.split_once('\t').unwrap_or((line, ""));
        let options = options.split(' ').map(str::to_string).collect();
        if path.trim() == "harness" {
            root.options = options; // the root's own line: `-C`, `--help`, `--version`
        } else {
            root.at(path.trim()).options = options;
        }
    }
    root
}

fn quoted(text: &str) -> String {
    pattern(r#""[^"]*"|'[^']*'|\\"[^"]*\\""#)
        .replace_all(text, "X")
        .into_owned()
}

/// What is wrong with one `harness …` a text names: a command or an action that does not exist,
/// an option the command does not take. Empty when it is fine — or cannot be told: a placeholder.
fn problems_in(span: &str, command: &CommandLine) -> Vec<String> {
    let body = span.split(" -- ").next().unwrap_or("");
    let body = quoted(body); // quoted arguments are not commands
    let body = ["[", "]", "…", "...", "\\"]
        .iter()
        .fold(body, |text, noise| text.replace(noise, " "));
    let mut tokens: Vec<&str> = body.split_whitespace().skip(1).collect();
    if tokens.first() == Some(&"-C") {
        tokens = if tokens.len() >= 2 {
            tokens[2..].to_vec()
        } else {
            Vec::new()
        };
    }
    if tokens.is_empty() {
        return Vec::new();
    }
    let mut current = command;
    let (mut depth, mut index) = (0, 0);
    while !current.actions.is_empty() && index < tokens.len() {
        let token = tokens[index];
        if token.starts_with('-') {
            break;
        }
        if token.starts_with('<') || token == "X" {
            return Vec::new();
        }
        let alternatives: Vec<&str> = token
            .split(|c| c == '|' || c == '·' || c == ',')
            .filter(|part| !part.is_empty())
            .collect();
        let unknown = alternatives
            .iter()
            .copied()
            .find(|part| !current.actions.contains_key(*part));
        if let Some(unknown) = unknown {
            // `harness playbook <name>` prints a page: the name a text gives has to be one that ships.
            if depth == 1 && tokens[0] == "playbook" && alternatives.len() == 1 {
                let page = Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("data/playbooks")
                    .join(format!("{unknown}.md"));
                return if page.is_file() {
                    Vec::new()
                } else {
                    vec![format!("no playbook '{unknown}' ships")]
                };
            }
            // `harness judge <fork>` prints the question at a fork, beside its action `take`.
            const FORKS: [&str; 6] = ["worth", "budget", "who", "option", "test", "turn"];
            if depth == 1
                && tokens[0] == "judge"
                && alternatives.iter().all(|part| FORKS.contains(part))
            {
                break;
            }
            return vec![format!(
                "unknown {} '{}'",
                if depth == 0 { "command" } else { "action" },
                unknown
            )];
        }
        if alternatives.len() > 1 {
            return Vec::new();
        }
        current = &current.actions[alternatives[0]];
        depth += 1;
        index += 1;
    }
    let mut problems = Vec::new();
    for token in &tokens[index..] {
        let short =
            token.len() == 2 && token.starts_with('-') && token.as_bytes()[1].is_ascii_alphabetic();
        let is_option = token.starts_with("--") || short;
        if !is_option {
            continue;
        }
        let name = token
            .split('=')
            .next()
            .unwrap_or("")
            .trim_end_matches(['.', ',', ';', ':', ')']);
        if !current.options.contains(name) {
            problems.push(format!("unknown option {name}"));
        }
    }
    problems
}

// --- shell blocks -----------------------------------------------------------------------------

const FENCE: &str = r"(?ms)^```([\w-]*)[ \t]*\n(.*?)^```[ \t]*$";
const SHELL_BLOCKS: [&str; 5] = ["sh", "bash", "shell", "zsh", "console"];

/// The line with everything inside quotes blanked, so operators and `#` inside them are not seen.
fn mask_quotes(line: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(line.len());
    let mut quote = ' ';
    for &c in line {
        if quote != ' ' {
            out.push(if c == quote { c } else { 'X' });
            if c == quote {
                quote = ' ';
            }
        } else {
            out.push(c);
            if c == '"' || c == '\'' {
                quote = c;
            }
        }
    }
    out
}

/// One shell line as its simple commands, without a trailing comment.
fn simple_commands(line: &str) -> Vec<String> {
    let line: Vec<char> = line.chars().collect();
    let masked = mask_quotes(&line);
    let comment =
        (0..masked.len()).find(|&i| masked[i] == '#' && (i == 0 || masked[i - 1].is_whitespace()));
    let end = comment.unwrap_or(line.len());
    let (line, masked) = (&line[..end], &masked[..end]);
    let mut found = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while at < masked.len() {
        let width = match masked[at] {
            '&' if masked.get(at + 1) == Some(&'&') => 2,
            '|' if masked.get(at + 1) == Some(&'|') => 2,
            ';' => 1,
            '|' => 1,
            _ => 0,
        };
        if width > 0 {
            found.push(line[start..at].iter().collect::<String>());
            at += width;
            start = at;
        } else {
            at += 1;
        }
    }
    found.push(line[start..].iter().collect::<String>());
    found
        .into_iter()
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

/// `harness …` when this simple command runs harness (by any path, after any VAR=value), else none.
fn harness_call(command: &str) -> Option<String> {
    let command = pattern(r#"^(?:[A-Za-z_][A-Za-z0-9_]*=(?:"[^"]*"|'[^']*'|\S*)\s+)+"#)
        .replace(command, "")
        .into_owned();
    let command = pattern(r"^\$\s+").replace(&command, "").into_owned();
    let (head, rest) = match command.split_once(' ') {
        Some((head, rest)) => (head, rest),
        None => (command.as_str(), ""),
    };
    let head = head.trim_matches(|c| c == '"' || c == '\'');
    if head == "harness" || head.ends_with("/harness") {
        Some(format!("harness {rest}").trim().to_string())
    } else {
        None
    }
}

/// `(line number, `harness …`)` for every harness command inside a fenced block: read the way a
/// shell reads a shell block, and as a transcript line elsewhere (`agent   harness done …`).
fn commands_in_blocks(text: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let fence = pattern(FENCE);
    for blocks in fence.captures_iter(text) {
        let blocks = blocks.expect("a fenced block that matched");
        let language = blocks.get(1).map_or("", |m| m.as_str());
        let body = blocks.get(2).expect("the block's body").as_str();
        let first = line_of(text, blocks.get(2).expect("the block's body").start());
        let mut logical: Vec<(usize, String)> = Vec::new();
        let mut pending = String::new();
        let mut pending_line = 0;
        for (offset, raw) in body.lines().enumerate() {
            if pending.is_empty() {
                pending_line = first + offset;
            }
            let trimmed = raw.trim_end();
            if let Some(without) = trimmed.strip_suffix('\\') {
                pending.push_str(without);
                pending.push(' ');
                continue;
            }
            let mut whole = pending.clone();
            whole.push_str(raw);
            logical.push((pending_line, whole));
            pending.clear();
        }
        let transcript = pattern(r"^(?:agent|you)\s+(harness\s.*)$");
        for (number, line) in logical {
            let calls: Vec<String> = if SHELL_BLOCKS.contains(&language) {
                simple_commands(line.trim())
                    .iter()
                    .filter_map(|command| harness_call(command))
                    .collect()
            } else {
                transcript
                    .captures(&line)
                    .ok()
                    .flatten()
                    .and_then(|said| said.get(1))
                    .and_then(|said| simple_commands(said.as_str()).first().cloned())
                    .into_iter()
                    .collect()
            };
            for call in calls {
                found.push((
                    number,
                    call.split_whitespace().collect::<Vec<_>>().join(" "),
                ));
            }
        }
    }
    found
}

// --- links ------------------------------------------------------------------------------------

/// The anchors GitHub gives the headings of a Markdown document.
fn anchors_of(text: &str) -> BTreeSet<String> {
    let heading = pattern(r"^#{1,6}\s+(.*?)\s*#*\s*$");
    let link = pattern(r"\[([^\]]*)\]\([^)]*\)");
    let other = pattern(r"[^\w\- ]");
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut found = BTreeSet::new();
    for line in pattern(r"(?s)```.*?```").replace_all(text, "").lines() {
        let Ok(Some(title)) = heading.captures(line) else {
            continue;
        };
        let title = link.replace_all(&title[1], "$1").into_owned();
        let slug = other
            .replace_all(&title.to_lowercase(), "")
            .into_owned()
            .replace(' ', "-");
        let count = seen.entry(slug.clone()).or_insert(0);
        found.insert(if *count == 0 {
            slug
        } else {
            format!("{slug}-{count}")
        });
        *count += 1;
    }
    found
}

// --- bilingual documents ------------------------------------------------------------------------

fn bilingual_page(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "md")
        && (path.components().count() == 1
            || path.starts_with("docs")
            || path.starts_with("examples")
            || path.starts_with("orca")
            || (path.starts_with("integrations") && !path.ends_with("SKILL.md")))
}

fn is_chinese(path: &Path) -> bool {
    path.to_string_lossy().ends_with(".zh-CN.md")
}

// Check deletions too. A rename must remove both old names and add both new ones.
fn unpaired_changes(changed: &BTreeSet<PathBuf>) -> Vec<PathBuf> {
    changed
        .iter()
        .filter(|path| bilingual_page(path))
        .filter(|path| {
            let other = if is_chinese(path) {
                path.with_extension("").with_extension("md")
            } else {
                chinese_edition(path)
            };
            !changed.contains(&other)
        })
        .cloned()
        .collect()
}

#[test]
fn both_editions_change_together() {
    let Ok(base) = std::env::var("DOCS_BASE_SHA") else {
        return;
    };
    if base.is_empty() {
        return;
    }
    let diff = Command::new("git")
        .current_dir(root())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            &base,
            "HEAD",
            "--",
        ])
        .output()
        .expect("git diff");
    assert!(
        diff.status.success(),
        "{}",
        String::from_utf8_lossy(&diff.stderr)
    );
    let changed = std::str::from_utf8(&diff.stdout)
        .unwrap()
        .split_terminator('\0')
        .map(PathBuf::from)
        .collect();
    let missing = unpaired_changes(&changed);
    assert!(
        missing.is_empty(),
        "Update both editions in this PR. One-sided changes: {missing:?}"
    );
}

#[test]
fn a_body_edit_in_either_language_needs_its_pair() {
    let en = PathBuf::from("docs/sub/guide.v2.md");
    let zh = chinese_edition(&en);
    for path in [&en, &zh] {
        assert_eq!(
            unpaired_changes(&BTreeSet::from([path.clone()])),
            vec![path.clone()]
        );
    }
    assert!(unpaired_changes(&BTreeSet::from([en, zh])).is_empty());
}

fn chinese_edition(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .expect("a document file name")
        .to_string_lossy();
    let stem = name.strip_suffix(".md").unwrap_or(&name);
    path.with_file_name(format!("{stem}.zh-CN.md"))
}

/// Whether `text` carries a Markdown link whose target is the file `target` in the same directory.
fn links_to_file(text: &str, target: &str) -> bool {
    let link = pattern(r"\[[^\]\n]+\]\(([^)\s]+)\)");
    link.captures_iter(text).flatten().any(|found| {
        let file = found[1].split('#').next().unwrap_or("");
        file.trim_start_matches("./") == target
    })
}

/// The heading levels of a document, in order, ignoring fenced code blocks.
fn heading_outline(text: &str) -> Vec<usize> {
    let heading = pattern(r"^(#{1,6})\s+\S");
    let prose = pattern(r"(?s)```.*?```").replace_all(text, "").into_owned();
    prose
        .lines()
        .filter_map(|line| heading.captures(line).ok().flatten())
        .map(|found| found[1].len())
        .collect()
}

fn fenced_blocks(text: &str) -> usize {
    pattern(FENCE).captures_iter(text).count()
}

fn has_chinese(text: &str) -> bool {
    text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

/// What differs between the structure of an English document and its Chinese edition, if anything.
fn outline_difference(english: &str, chinese: &str) -> Option<String> {
    let english_outline = heading_outline(english);
    let chinese_outline = heading_outline(chinese);
    if english_outline != chinese_outline {
        let at = english_outline
            .iter()
            .zip(&chinese_outline)
            .position(|(a, b)| a != b)
            .unwrap_or(english_outline.len().min(chinese_outline.len()));
        let level = |outline: &[usize]| {
            outline
                .get(at)
                .map_or_else(|| "none".to_string(), |depth| format!("H{depth}"))
        };
        return Some(format!(
            "heading structure differs at heading #{} (English {}, Chinese {}); English has {} headings, Chinese {}",
            at + 1,
            level(&english_outline),
            level(&chinese_outline),
            english_outline.len(),
            chinese_outline.len()
        ));
    }
    let english_blocks = fenced_blocks(english);
    let chinese_blocks = fenced_blocks(chinese);
    if english_blocks != chinese_blocks {
        return Some(format!(
            "code block count differs (English {english_blocks}, Chinese {chinese_blocks})"
        ));
    }
    None
}

#[test]
fn every_english_document_has_a_synced_chinese_edition() {
    let shipped: BTreeSet<PathBuf> = shipped_files().into_iter().collect();
    let pages: BTreeSet<_> = shipped
        .iter()
        .filter(|path| bilingual_page(path.strip_prefix(root()).unwrap()))
        .cloned()
        .collect();
    let english: Vec<_> = pages
        .iter()
        .filter(|path| !is_chinese(path))
        .cloned()
        .collect();
    assert!(
        english.len() >= 30,
        "the bilingual scope found only {} English documents; did the scan break?",
        english.len()
    );
    let mut problems = Vec::new();
    let mut paired = BTreeSet::new();
    for en_path in &english {
        let en_rel = relative(en_path);
        let zh_path = chinese_edition(en_path);
        let zh_rel = relative(&zh_path);
        if !zh_path.is_file() {
            problems.push(format!("{en_rel}: missing Chinese edition {zh_rel}"));
            continue;
        }
        paired.insert(zh_path.clone());
        if !shipped.contains(&zh_path) {
            problems.push(format!(
                "{zh_rel}: not scanned as a shipped file (command, link and path checks would skip it)"
            ));
        }
        let en_text = read(en_path);
        let zh_text = read(&zh_path);
        if zh_text.trim().is_empty() {
            problems.push(format!("{zh_rel}: exists but is empty"));
        } else if !has_chinese(&zh_text) {
            problems.push(format!("{zh_rel}: has no Simplified Chinese text"));
        }
        let zh_name = zh_path.file_name().unwrap().to_string_lossy().into_owned();
        let en_name = en_path.file_name().unwrap().to_string_lossy().into_owned();
        if !links_to_file(&en_text, &zh_name) {
            problems.push(format!("{en_rel}: no language switch link to {zh_name}"));
        }
        if !links_to_file(&zh_text, &en_name) {
            problems.push(format!(
                "{zh_rel}: no language switch link back to {en_name}"
            ));
        }
        if let Some(difference) = outline_difference(&en_text, &zh_text) {
            problems.push(format!("{en_rel} ≠ {zh_rel}: {difference}"));
        }
    }
    for path in pages.difference(&paired).filter(|path| is_chinese(path)) {
        problems.push(format!(
            "{}: Chinese edition has no English original",
            relative(path)
        ));
    }
    assert!(
        problems.is_empty(),
        "the Chinese editions are out of sync ({} problem(s)):\n{}",
        problems.len(),
        problems.join("\n")
    );
}

#[test]
fn the_bilingual_checker_catches_missing_links_and_a_changed_outline() {
    assert!(links_to_file(
        "[简体中文](a.zh-CN.md) · [Docs](docs/README.md)",
        "a.zh-CN.md"
    ));
    assert!(!links_to_file("[English](a.md)", "a.zh-CN.md"));
    assert_eq!(
        chinese_edition(Path::new("docs/a.md")),
        Path::new("docs/a.zh-CN.md")
    );
    assert!(has_chinese("标题"));
    assert!(!has_chinese("Title"));
    assert!(outline_difference(
        "# Title\n## A\n### A1\n## B\n",
        "# 标题\n## 甲\n### 甲一\n## 乙\n"
    )
    .is_none());
    let difference = outline_difference("# Title\n## A\n### A1\n## B\n", "# 标题\n## 甲\n## 乙\n")
        .expect("a different heading structure");
    assert!(
        difference.contains("heading structure differs at heading #3"),
        "{difference}"
    );
    let difference =
        outline_difference("# Title\n## A\n", "# 标题\n## 甲\n```sh\nharness ok\n```\n")
            .expect("a different code block count");
    assert!(
        difference.contains("code block count differs"),
        "{difference}"
    );
    // A heading inside a code fence is not part of the outline.
    assert!(outline_difference(
        "# T\n## A\n```sh\n## not a heading\n```\n",
        "# 标题\n## 甲\n```sh\n## 也不是标题\n```\n"
    )
    .is_none());
}

// --- the design brief and its requirement pages --------------------------------------------------

fn requirements() -> PathBuf {
    root().join("docs/requirements")
}

/// One edition of the brief and the words its pages use.
struct Edition {
    brief: &'static str,
    /// What a status is called, in the order of the columns of the brief's count table.
    statuses: [&'static str; 3],
    status_row: &'static str,
    parts: [&'static str; 5],
}

const EDITIONS: [Edition; 2] = [
    Edition {
        brief: "docs/design-brief.md",
        statuses: ["built", "partial", "advice"],
        status_row: "Status",
        parts: [
            "Requirement and scope",
            "Design",
            "Implementation",
            "Evaluation",
            "Open questions",
        ],
    },
    Edition {
        brief: "docs/design-brief.zh-CN.md",
        statuses: ["已建成", "部分", "建议"],
        status_row: "状态",
        parts: ["需求与范围", "设计", "实现", "评测", "待决问题"],
    },
];

/// The cells of a Markdown table row.
fn cells(line: &str) -> Vec<&str> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').unwrap_or(line);
    line.split(" | ").map(str::trim).collect()
}

/// What is wrong between one edition of the brief and the requirement pages beside it: a row with
/// no page, a page that states another status or lacks a part, an open row nobody tracks, a count
/// that is not the count of the rows. Also returns the pages the rows link to.
fn brief_problems(
    edition: &Edition,
    brief: &str,
    page: &dyn Fn(&str) -> Option<String>,
) -> (Vec<String>, BTreeSet<String>) {
    let row = pattern(r"^\| \[([MHXA]\d+)\]\(requirements/([^)]+)\) \| ");
    let mut problems = Vec::new();
    let mut pages = BTreeSet::new();
    let mut counted: BTreeMap<char, [usize; 3]> = BTreeMap::new();
    for line in brief.lines() {
        let Ok(Some(found)) = row.captures(line) else {
            if pattern(r"^\| \[?[MHXA]\d+\]? ?\|")
                .is_match(line)
                .unwrap_or(false)
            {
                problems.push(format!("a requirement without a page: {line}"));
            }
            continue;
        };
        let (id, file) = (&found[1], &found[2]);
        pages.insert(file.to_string());
        let cells = cells(line);
        let status = edition.statuses.iter().position(|status| {
            cells
                .get(2)
                .is_some_and(|cell| cell.starts_with(&format!("**{status}**")))
        });
        let Some(status) = status else {
            problems.push(format!("{id}: the row starts with no known status"));
            continue;
        };
        let area = id.chars().next().expect("an id");
        counted.entry(area).or_default()[status] += 1;
        if status != 0 && !line.contains("/issues/") {
            problems.push(format!("{id}: not built, and no issue tracks it"));
        }
        let Some(text) = page(file) else {
            problems.push(format!("{id}: {file} does not exist"));
            continue;
        };
        if !text.starts_with(&format!("# {id} · ")) {
            problems.push(format!("{file}: is not titled {id}"));
        }
        let said = format!(
            "| {} | **{}** |",
            edition.status_row, edition.statuses[status]
        );
        if !text.contains(&said) {
            problems.push(format!(
                "{file}: does not state the status of its row, {said}"
            ));
        }
        let prose = pattern(r"(?s)```.*?```")
            .replace_all(&text, "")
            .into_owned();
        let parts: Vec<&str> = prose
            .lines()
            .filter_map(|line| line.strip_prefix("## "))
            .collect();
        if parts != edition.parts {
            problems.push(format!(
                "{file}: its parts are {parts:?}, not {:?}",
                edition.parts
            ));
        }
    }
    // The count table: an area's row starts with its number, in the order the areas come.
    let count = pattern(r"^\| \d\. [^|]+ \| (\d+) \| (\d+) \| (\d+) \| (\d+) \| (\d+) \|");
    let areas: Vec<[usize; 5]> = brief
        .lines()
        .filter_map(|line| count.captures(line).ok().flatten())
        .map(|found| [1, 2, 3, 4, 5].map(|at| found[at].parse().expect("a count")))
        .collect();
    let said: Vec<[usize; 4]> = areas
        .iter()
        .map(|area| [area[0], area[1], area[2], area[3]])
        .collect();
    let rows: Vec<[usize; 4]> = ['M', 'H', 'X', 'A']
        .iter()
        .map(|area| counted.get(area).copied().unwrap_or_default())
        .map(|[built, partial, advice]| [built + partial + advice, built, partial, advice])
        .collect();
    if said != rows {
        problems.push(format!(
            "the count table says {said:?}; the rows are {rows:?}"
        ));
    }
    // The table's last row sums the columns above it. Every other check in this file holds the
    // area rows to the requirement pages and never reads this row, so a mirror whose total was
    // left behind by a merge passes them all: `0.2.15` shipped with one edition saying 21 partial
    // and the other 20. It is found by its shape -- a whole row in bold -- because each edition
    // writes the word in its own language, and a check that looks for `All` cannot see `总计`.
    let whole = pattern(
        r"^\| \*\*[^|]+\*\* \| \*\*(\d+)\*\* \| \*\*(\d+)\*\* \| \*\*(\d+)\*\* \| \*\*(\d+)\*\* \| \*\*(\d+)\*\* \|",
    );
    let stated: Vec<[usize; 5]> = brief
        .lines()
        .filter_map(|line| whole.captures(line).ok().flatten())
        .map(|found| [1, 2, 3, 4, 5].map(|at| found[at].parse().expect("a count")))
        .collect();
    let summed = areas.iter().fold([0usize; 5], |mut total, area| {
        for (at, count) in area.iter().enumerate() {
            total[at] += count;
        }
        total
    });
    // No two of the brief's prose paragraphs may open alike. The attestation that every row was read
    // against the code is such a paragraph, and `main` carried three copies of it with three different
    // date lists -- one the union of the other two -- because two branches each appended their own date
    // to their own copy and git merged both without a conflict. Each copy dragged the paragraph after it
    // along, so checking only the bold sentence would leave half the duplicate standing: a check written
    // for one of a pair of lines does not cover the pair.
    //
    // The opening is compared, not the whole paragraph, because that is what such copies share -- each
    // carries its own tail, so equality finds nothing. No word of the text is named, since each edition
    // writes it in its own language. Table rows, headings, list items and quotes are left out: they
    // repeat an opening for good reasons, and they are not what a merge duplicates. A list marker is
    // A paragraph is long enough to compare once it HAS the 40 characters compared, not once it has
    // more: at exactly 40 the opening is the whole line, which is as true a duplicate as any. A probe
    // of exactly 40 characters passed against `> 40` and was read as the check failing, until the
    // probe itself was counted. A list marker is
    // the bullet and the space after it: `*` alone would exclude every bold paragraph, which is the
    // one shape this check exists for -- as a probe against the three copies showed, by reporting the
    // prose and not the sentence above it.
    let mut openings: Vec<String> = Vec::new();
    for line in brief.lines() {
        let line = line.trim();
        let structural = line.starts_with('|')
            || line.starts_with('#')
            || line.starts_with('>')
            || line.starts_with("- ")
            || line.starts_with("* ")
            || line.chars().next().is_some_and(|c| c.is_ascii_digit());
        if line.chars().count() >= 40 && !structural {
            let opening: String = line.chars().take(40).collect();
            if openings.contains(&opening) {
                problems.push(format!(
                    "two paragraphs of the brief open with {opening:?}: a merge copied one of them"
                ));
            } else {
                openings.push(opening);
            }
        }
    }
    match stated.as_slice() {
        [total] if *total == summed => {}
        [total] => problems.push(format!(
            "the count table's total row says {total:?}; the {} rows above it sum to {summed:?}",
            areas.len()
        )),
        [] => problems.push(
            "the count table has no total row: a whole row in bold, summing the columns"
                .to_string(),
        ),
        many => problems.push(format!(
            "the count table has {} rows wholly in bold; one of them is its total",
            many.len()
        )),
    }
    (problems, pages)
}

#[test]
fn every_requirement_of_the_brief_has_a_page_that_agrees_with_it() {
    for edition in &EDITIONS {
        let brief = read(&root().join(edition.brief));
        let (mut problems, pages) = brief_problems(edition, &brief, &|file| {
            let path = requirements().join(file);
            path.is_file().then(|| read(&path))
        });
        let chinese = edition.brief.ends_with(".zh-CN.md");
        for entry in std::fs::read_dir(requirements())
            .expect("docs/requirements")
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".zh-CN.md") == chinese && !pages.contains(&name) {
                problems.push(format!("{name}: no row of the brief links to it"));
            }
        }
        assert!(
            pages.len() >= 36,
            "{}: only {} rows found",
            edition.brief,
            pages.len()
        );
        assert!(
            problems.is_empty(),
            "{}:\n{}",
            edition.brief,
            problems.join("\n")
        );
    }
}

/// The rows `part | [file](../../path) | symbols` of a page whose symbols the file does not hold.
fn missing_symbols(text: &str, source: &dyn Fn(&str) -> Option<String>) -> (usize, Vec<String>) {
    let link = pattern(r"^\[[^\]]+\]\(\.\./\.\./([^)#]+)\)$");
    let symbol = pattern(r"`([^`]+)`");
    let (mut rows, mut problems) = (0, Vec::new());
    for line in text.lines().filter(|line| line.starts_with('|')) {
        let cells = cells(line);
        let [_, file, symbols] = cells.as_slice() else {
            continue;
        };
        let Ok(Some(found)) = link.captures(*file) else {
            continue;
        };
        rows += 1;
        let file = &found[1];
        let Some(source) = source(file) else {
            problems.push(format!("{file} does not exist"));
            continue;
        };
        for found in symbol.captures_iter(*symbols).flatten() {
            if !source.contains(&found[1]) {
                problems.push(format!("{file} has no `{}`", &found[1]));
            }
        }
    }
    (rows, problems)
}

#[test]
fn a_requirement_page_names_only_code_that_exists() {
    let mut problems = Vec::new();
    for entry in std::fs::read_dir(requirements())
        .expect("docs/requirements")
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        let (rows, missing) = missing_symbols(&read(&entry.path()), &|file| {
            let path = root().join(file);
            path.is_file().then(|| read(&path))
        });
        if rows == 0 {
            problems.push(format!("{name}: names no code"));
        }
        problems.extend(missing.iter().map(|missing| format!("{name}: {missing}")));
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

/// The lines of one source file where the product itself runs `git worktree add`, counted from 1.
/// A top-level `mod` whose name holds `test`, or that `#[cfg(test)]` marks, does not count: what a
/// test makes it also removes, and H3 is about what a session leaves on the machine.
fn worktree_sites(text: &str) -> Vec<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let opens = pattern(r"^(pub )?mod ([A-Za-z0-9_]+) \{");
    let (mut sites, mut in_test) = (Vec::new(), false);
    for (index, line) in lines.iter().enumerate() {
        if !in_test {
            if let Ok(Some(found)) = opens.captures(line) {
                let named_test = found
                    .get(2)
                    .is_some_and(|name| name.as_str().contains("test"));
                let marked = lines[..index]
                    .iter()
                    .rev()
                    .find(|line| !line.trim().is_empty())
                    .is_some_and(|line| line.trim() == "#[cfg(test)]");
                in_test = named_test || marked;
            }
        } else if *line == "}" {
            in_test = false;
            continue;
        }
        if in_test {
            continue;
        }
        let here = line.contains("\"worktree\", \"add\"");
        let split = line.trim_end().ends_with("\"worktree\",")
            && lines[index + 1..]
                .iter()
                .find(|line| !line.trim().is_empty())
                .is_some_and(|line| line.trim().starts_with("\"add\""));
        if here || split {
            sites.push(index + 1);
        }
    }
    sites
}

/// Every source file of the product under `rust/src`, as (path from the checkout, text).
fn product_sources() -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut stack = vec![root().join("rust/src")];
    while let Some(directory) = stack.pop() {
        for entry in std::fs::read_dir(&directory).expect("rust/src").flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                let name = path
                    .strip_prefix(root())
                    .expect("under the checkout")
                    .to_string_lossy()
                    .replace('\\', "/");
                found.push((name, read(&path)));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn the_h3_page_names_every_place_the_product_makes_a_worktree() {
    let mut sites: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (name, text) in product_sources() {
        let found = worktree_sites(&text);
        if !found.is_empty() {
            sites.insert(name, found);
        }
    }
    let total: usize = sites.values().map(Vec::len).sum();
    assert_eq!(
        total, 7,
        "the places the product makes a worktree changed ({sites:?}): say in \
         docs/requirements/H3-reclaimed-environments.md, and in the Chinese page, what the new one \
         makes and when it takes its lease, then correct this count"
    );
    let mut problems = Vec::new();
    for page in [
        "docs/requirements/H3-reclaimed-environments.md",
        "docs/requirements/H3-reclaimed-environments.zh-CN.md",
    ] {
        let text = read(&root().join(page));
        for name in sites.keys() {
            // `evolve/mod.rs` is named with its directory: a page saying `mod.rs` would say nothing.
            let shown = name
                .strip_prefix("rust/src/")
                .expect("under rust/src")
                .to_string();
            if !text.contains(&shown) {
                problems.push(format!(
                    "{page}: does not name {shown}, which makes a worktree"
                ));
            }
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn the_worktree_site_reader_skips_tests_and_reads_both_spellings() {
    let source = "fn one() {\n    util::git(p, &[\"worktree\", \"add\", \"x\"]);\n}\n\
                  fn two() {\n    util::git(\n        p,\n        &[\n            \"worktree\",\n\
                  \x20           \"add\",\n        ],\n    );\n}\n";
    assert_eq!(
        worktree_sites(source),
        vec![2, 8],
        "both spellings are read"
    );
    let in_tests = format!("{source}#[cfg(test)]\nmod inner {{\n    fn three() {{\n        util::git(p, &[\"worktree\", \"add\", \"y\"]);\n    }}\n}}\n");
    assert_eq!(
        worktree_sites(&in_tests),
        vec![2, 8],
        "a site inside a test module is not counted"
    );
    let named = format!("{source}mod command_tests {{\n    fn three() {{\n        util::git(p, &[\"worktree\", \"add\", \"y\"]);\n    }}\n}}\n");
    assert_eq!(
        worktree_sites(&named),
        vec![2, 8],
        "a module whose name says tests is not counted either"
    );
    let after =
        format!("{in_tests}fn four() {{\n    util::git(p, &[\"worktree\", \"add\", \"z\"]);\n}}\n");
    assert_eq!(
        worktree_sites(&after).len(),
        3,
        "the product code after a test module is counted again"
    );
}

#[test]
fn the_brief_checker_catches_a_page_that_disagrees() {
    let edition = &EDITIONS[0];
    // The table has the shape the real brief's has, the total row included: a miniature that is
    // missing a column cannot stand for the document, and the checks that read that column would
    // pass here while seeing nothing.
    let table = "| 1. Method | 1 | 0 | 1 | 0 | 0 | 0.4 |\n| 2. A | 0 | 0 | 0 | 0 | 0 | x |\n\
                 | 3. B | 0 | 0 | 0 | 0 | 0 | x |\n| 4. C | 0 | 0 | 0 | 0 | 0 | x |\n\
                 | **All** | **1** | **0** | **1** | **0** | **0** | |\n";
    let brief = |row: &str| format!("{table}{row}\n");
    let page = "# M1 · Priority\n| Status | **partial** |\n## Requirement and scope\n## Design\n## Implementation\n## Evaluation\n## Open questions\n";
    let problems =
        |row: &str, page: &str| brief_problems(edition, &brief(row), &|_| Some(page.to_string())).0;
    let good = "| [M1](requirements/M1-priority.md) | Priority | **partial** — x | y | [#1](https://github.com/o/r/issues/1) | 0.4 |";
    assert_eq!(problems(good, page), Vec::<String>::new());
    // A total row a merge left behind, and a table with none at all. Nothing else in this file
    // reads that row, so without these two the check above would pass whether or not it looked:
    // `0.2.15` shipped with one edition's total saying 21 partial and the other's 20.
    let whole = "| **All** | **1** | **0** | **1** | **0** | **0** | |";
    let behind = brief(good).replace(
        whole,
        "| **All** | **1** | **0** | **2** | **0** | **0** | |",
    );
    let found = brief_problems(edition, &behind, &|_| Some(page.to_string())).0;
    assert!(
        found
            .iter()
            .any(|problem| problem.contains("total row says [1, 0, 2, 0, 0]")
                && problem.contains("sum to [1, 0, 1, 0, 0]")),
        "a total that does not sum is reported: {found:?}"
    );
    let gone = brief(good).replace(&format!("{whole}\n"), "");
    let found = brief_problems(edition, &gone, &|_| Some(page.to_string())).0;
    assert!(
        found.iter().any(|problem| problem.contains("no total row")),
        "a missing total row is reported: {found:?}"
    );
    let one = |row: &str, page: &str, expected: &str| {
        let found = problems(row, page);
        assert!(
            found.iter().any(|problem| problem.contains(expected)),
            "{expected}: {found:?}"
        );
    };
    one(
        good,
        &page.replace("partial", "built"),
        "does not state the status",
    );
    one(good, &page.replace("## Evaluation\n", ""), "its parts are");
    one(
        &good.replace("https://github.com/o/r/issues/1", "x"),
        page,
        "no issue tracks it",
    );
    one(
        &good.replace("**partial**", "**advice**"),
        page,
        "the count table says",
    );
    one(
        "| M1 | Priority | **partial** — x | y | z | 0.4 |",
        page,
        "without a page",
    );

    let source = |_: &str| Some("fn stall() {}".to_string());
    let row = "| Stall | [hooks.rs](../../rust/src/hooks.rs) | `stall` |";
    assert_eq!(missing_symbols(row, &source), (1, Vec::new()));
    assert_eq!(
        missing_symbols(&row.replace("`stall`", "`gone`"), &source)
            .1
            .len(),
        1
    );
}

// --- the binary, in a home of this test's own ---------------------------------------------------

struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new() -> Scratch {
        let dir = std::env::temp_dir().join(format!(
            "harness-docs-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|at| at.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(dir.join("user-home")).unwrap();
        std::fs::create_dir_all(dir.join("harness-home")).unwrap();
        Scratch { dir }
    }

    /// Runs the binary with nothing of this shell but the PATH it needs; nothing here reaches the
    /// real `~/.harness` or any agent tool's settings.
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_harness"));
        command.args(args);
        command.env_clear().env("HARNESS_PATIENCE", "600");
        command.env("PATH", "/usr/bin:/bin");
        command.env("HOME", self.dir.join("user-home"));
        command.env("HARNESS_HOME", self.dir.join("harness-home"));
        command.env("LANG", "en_US.UTF-8");
        command.env("TZ", "UTC");
        command.env("GIT_CONFIG_NOSYSTEM", "1");
        command.env("GIT_CONFIG_GLOBAL", "/dev/null");
        command
            .output()
            .map(|output| {
                (
                    output.status.code().unwrap_or(-1),
                    String::from_utf8_lossy(&output.stdout).into_owned(),
                    String::from_utf8_lossy(&output.stderr).into_owned(),
                )
            })
            .expect("the harness binary runs")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

// --- the tests ---------------------------------------------------------------------------------

#[test]
fn every_command_a_text_names_exists_with_those_options() {
    let command = product_command_line();
    let span = pattern(r"`(harness(?: [^`\n]*)?)`");
    let mut problems = Vec::new();
    let mut mentions = 0;
    for path in shipped_files() {
        let text = read(&path);
        for found in span.find_iter(&text).flatten() {
            mentions += 1;
            let said = found.as_str().trim_matches('`');
            for problem in problems_in(said, &command) {
                problems.push(format!(
                    "{}:{} `{}` — {}",
                    relative(&path),
                    line_of(&text, found.start()),
                    said,
                    problem
                ));
            }
        }
    }
    assert!(
        mentions > 300,
        "the scan found suspiciously few mentions ({mentions}); did the pattern break?"
    );
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn every_command_in_a_code_block_exists_with_those_options() {
    let command = product_command_line();
    let mut problems = Vec::new();
    let mut mentions = 0;
    for path in shipped_files() {
        if !path.to_string_lossy().ends_with(".md") {
            continue;
        }
        let text = read(&path);
        for (line, call) in commands_in_blocks(&text) {
            mentions += 1;
            for problem in problems_in(&call, &command) {
                problems.push(format!("{}:{} {call} — {problem}", relative(&path), line));
            }
        }
    }
    assert!(
        mentions > 40,
        "the scan found suspiciously few commands ({mentions}); did the pattern break?"
    );
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn the_block_reader_finds_commands_the_way_a_shell_would() {
    let text = [
        "```sh",
        "cd repo && harness init   # adopt it",
        "HARNESS_HOME=~/.h2 harness setup --name \"Grace; SRE\" \\",
        "    --role \"SRE\"",
        "export X=\"$(mktemp -d)\" && ./bin/harness doctor | tail -1",
        "git commit -m 'harness done'",
        "```",
        "```text",
        "agent   harness done --summary \"x\"",
        "harness Do not stop here.",
        "```",
        "```json",
        "{\"harness\": \"harness verify\"}",
        "```",
    ]
    .join("\n");
    assert_eq!(
        commands_in_blocks(&text),
        vec![
            (2, "harness init".to_string()),
            (
                3,
                "harness setup --name \"Grace; SRE\" --role \"SRE\"".to_string()
            ),
            (5, "harness doctor".to_string()),
            (9, "harness done --summary \"x\"".to_string()),
        ]
    );
}

#[test]
fn the_checker_itself_catches_a_wrong_command() {
    let command = product_command_line();
    let problems = |span: &str| problems_in(span, &command);
    assert_eq!(
        problems("harness checkpoint -m \"x\""),
        Vec::<String>::new()
    );
    assert_eq!(
        problems("harness checkpoint -z \"x\""),
        ["unknown option -z"]
    );
    assert_eq!(
        problems("harness task new \"x\" --due 2h"),
        Vec::<String>::new()
    );
    assert_eq!(
        problems("harness task create \"x\""),
        ["unknown action 'create'"]
    );
    assert_eq!(problems("harness finish"), ["unknown command 'finish'"]);
    assert_eq!(problems("harness playbook testing"), Vec::<String>::new());
    assert_eq!(
        problems("harness playbook astrology"),
        ["no playbook 'astrology' ships"]
    );
    assert_eq!(
        problems("harness playbook share x --message y"),
        ["unknown option --message"]
    );
    assert_eq!(
        problems("harness done --message x"),
        ["unknown option --message"]
    );
    assert_eq!(problems("harness dod add|rm"), Vec::<String>::new());
    assert_eq!(problems("harness dod add|drop"), ["unknown action 'drop'"]);
    // What only the Rust binary has is a command like any other.
    assert_eq!(
        problems("harness economics score --task T-1"),
        Vec::<String>::new()
    );
    assert_eq!(problems("harness rsi check|adopt"), Vec::<String>::new());
    assert_eq!(
        problems("harness economics score --message x"),
        ["unknown option --message"]
    );
}

#[test]
fn every_command_explains_itself() {
    let scratch = Scratch::new();
    for line in command_line_text().lines().skip(1) {
        let path = line.split_once('\t').map_or(line, |(path, _)| path);
        let words: Vec<&str> = path.split(' ').filter(|word| !word.is_empty()).collect();
        let mut args = words.clone();
        args.push("--help");
        let (code, out, err) = scratch.run(&args);
        assert_eq!(code, 0, "`harness {path} --help`: {err}");
        assert!(
            out.contains(&format!("Usage: harness {path}")),
            "`harness {path} --help` does not say its own name:\n{out}"
        );
        let first = out.lines().next().unwrap_or("").trim();
        assert!(
            !first.is_empty() && !first.starts_with("Usage:") && !first.starts_with("Options:"),
            "`harness {path}` has no description:\n{out}"
        );
    }
}

#[test]
fn the_overview_lists_every_top_level_command() {
    let scratch = Scratch::new();
    let (code, out, err) = scratch.run(&["--help"]);
    assert_eq!(code, 0, "{err}");
    for line in command_line_text().lines().skip(1) {
        let path = line.split_once('\t').map_or(line, |(path, _)| path);
        let Some(top) = path.split(' ').next() else {
            continue;
        };
        if top == "version" {
            continue;
        }
        assert!(
            out.lines()
                .any(|row| row.split_whitespace().next() == Some(top)),
            "`harness --help` does not list `{top}`:\n{out}"
        );
    }
}

#[test]
fn what_is_always_loaded_stays_within_its_budget() {
    for (file, limit) in ALWAYS_LOADED_BUDGET {
        let size = read(&root().join(file)).chars().count();
        assert!(
            size <= limit,
            "{file} is {size} characters; its budget is {limit}"
        );
    }
}

/// An evidence id is a name for a record that lives on the machine that made it. Cited to someone
/// who cannot read that machine — in a pull request, an issue, a handoff — it is a serial number,
/// and on a machine given back when the session ends the record is soon nowhere at all. The text
/// that is loaded into every session must not be the thing that teaches the reader to send the id
/// in place of what the run printed (#14).
#[test]
fn what_is_always_loaded_never_sends_an_id_in_place_of_the_output() {
    for (file, _) in ALWAYS_LOADED_BUDGET {
        let text = read(&root().join(file));
        for forbidden in [
            "instead of pasting",
            "instead of the log",
            "rather than pasting",
        ] {
            assert!(
                !text.contains(forbidden),
                "{file} says {forbidden:?}: an evidence id stands for a record the reader cannot \
                 open, so it is cited with the line the run printed, never in place of it"
            );
        }
    }
}

#[test]
fn a_playbook_is_one_page() {
    let mut pages: Vec<PathBuf> = std::fs::read_dir(root().join("rust/data/playbooks"))
        .expect("the playbooks")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.to_string_lossy().ends_with(".md"))
        .collect();
    pages.sort();
    assert!(pages.len() >= 15, "the playbooks: {}", pages.len());
    for path in pages {
        let size = read(&path).chars().count();
        assert!(
            size <= ON_DEMAND_PAGE_BUDGET,
            "{} is {size} characters",
            path.file_name().unwrap().to_string_lossy()
        );
    }
}

#[test]
fn the_contract_names_only_what_the_skill_explains() {
    // The always-on contract is the short form; the skill is where each command it names is spelled out.
    let contract = read(&root().join("rust/data/contract.md"));
    let skill = read(&root().join("rust/data/skill/SKILL.md"));
    let named = pattern(r"`harness ([a-z]+)");
    let mut unexplained = BTreeSet::new();
    for found in named.captures_iter(contract.as_str()).flatten() {
        let name = &found[1];
        let spelled = Regex::new(&format!(r"harness {name}\b")).expect("a command name");
        if !spelled.is_match(&skill).unwrap_or(false) {
            unexplained.insert(name.to_string());
        }
    }
    assert!(
        unexplained.is_empty(),
        "named in the contract, not explained in the skill: {unexplained:?}"
    );
}

/// What an address may name and still ship: the placeholders the documentation uses.
const ADDRESS_EXCEPTIONS: [&str; 5] = [
    "users.noreply.github.com",
    "example.com",
    "example.org",
    "example.invalid",
    "github.com",
];

/// The address pattern as it stood before #482, kept as the reference the scan is held to.
const ADDRESS_WITH_LOOKAHEAD: &str = r"[\w.+-]+@(?!users\.noreply\.github\.com|example\.(?:com|org|invalid)|github\.com)[\w-]+\.(?:com|org|net|io|cn)\b";

/// Every address in `text` that is not one of the exceptions, with the byte offset it starts at.
///
/// The exceptions used to be a negative lookahead inside the pattern. A lookahead sends fancy-regex
/// to its backtracking engine, which walks a run of word characters again from every position in
/// it: on a sample dense in digests it counted a million backtracks, gave up, and the scan read
/// that as "no address here" (#482). Without the lookahead the pattern runs on the linear engine,
/// and the exceptions are applied here, to the text after the `@`, where the lookahead stood.
fn personal_addresses(text: &str) -> Vec<(usize, &str)> {
    static ANY_ADDRESS: OnceLock<regex::Regex> = OnceLock::new();
    let any_address = ANY_ADDRESS.get_or_init(|| {
        regex::Regex::new(r"[\w.+-]+@[\w-]+\.(?:com|org|net|io|cn)\b").expect("a static pattern")
    });
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(m) = any_address.find_at(text, from) {
        let at = m.start() + m.as_str().find('@').expect("the pattern's one @");
        if ADDRESS_EXCEPTIONS
            .iter()
            .any(|exception| text[at + 1..].starts_with(exception))
        {
            // The lookahead refused this address as it refused every start in the word run before
            // the `@`, and the next one may begin inside what was matched here: move one character
            // on, not past the match.
            from = m.start() + 1;
            while !text.is_char_boundary(from) {
                from += 1;
            }
        } else {
            found.push((m.start(), m.as_str()));
            from = m.end();
        }
    }
    found
}

/// Every path in `text` that names a machine's home directory, with the byte offset it starts at.
///
/// This one still runs on fancy-regex: its lookbehind and lookahead have no syntax on the linear
/// engine. That engine counts backtracks and gives up at a million, which a text of 900 kilobytes
/// reaches with nothing but the search moving from one start to the next — and a scan that gave up
/// is not a scan that found nothing, so the error fails the test.
fn home_paths(text: &str) -> Vec<(usize, &str)> {
    let home_path = pattern(
        r"(?<![\w.])/(?:Users|home)/(?!you\b|me\b|user\b|alice\b|\.\.\.|<)[A-Za-z0-9._-]+/",
    );
    home_path
        .find_iter(text)
        .map(|found| {
            let found = found.unwrap_or_else(|e| panic!("the home path scan gave up: {e}"));
            (found.start(), found.as_str())
        })
        .collect()
}

#[test]
fn no_machine_specific_paths_or_personal_addresses_are_shipped() {
    let mut problems = Vec::new();
    for path in shipped_files() {
        let text = read(&path);
        for (at, found) in home_paths(&text) {
            problems.push(format!(
                "{}:{} a home directory path: {found}",
                relative(&path),
                line_of(&text, at)
            ));
        }
        for (at, found) in personal_addresses(&text) {
            problems.push(format!(
                "{}:{} an e-mail address: {found}",
                relative(&path),
                line_of(&text, at)
            ));
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn the_scan_reports_a_home_path_and_an_address_where_it_finds_them() {
    // The shipped tree holds neither, so a scan that matched nothing at all would pass the test
    // above: hold it to text that has both, and to what may ship.
    let text = "\
- write to /Users/pat/work/harness and /home/pat/notes
- placeholders: /Users/you/, /home/me/, /home/user/, /home/alice/, /Users/.../, /Users/<name>/
- ask someone@gmail.com or first.last+tag@corp.net
- may ship: a@users.noreply.github.com, b@example.com, c@example.org, d@example.invalid, e@github.com
- not an address: a@x.comx, a@x.invalid, a@example.community, a@x.co
";
    let paths: Vec<&str> = home_paths(text)
        .into_iter()
        .map(|(_, found)| found)
        .collect();
    assert_eq!(paths, ["/Users/pat/", "/home/pat/"]);
    let addresses: Vec<&str> = personal_addresses(text)
        .into_iter()
        .map(|(_, found)| found)
        .collect();
    assert_eq!(addresses, ["someone@gmail.com", "first.last+tag@corp.net"]);
}

#[test]
fn address_scan_agrees_with_the_lookahead_it_replaces() {
    let lookahead = pattern(ADDRESS_WITH_LOOKAHEAD);
    let mut texts: Vec<String> = [
        // An address, and the ones that may ship.
        "someone@gmail.com",
        "first.last+tag@sub.example.org",
        "a@users.noreply.github.com",
        "a@example.com",
        "a@example.org",
        "a@example.invalid",
        "a@github.com",
        // The exceptions are prefixes of what follows the @: a longer domain is refused as well.
        "a@example.community",
        "a@example.com.cn",
        "a@example.com-",
        "a@github.com.cn",
        "a@github.community",
        "a@users.noreply.github.com.cn",
        "a@example.invalid.com",
        // …and the domain has to end at a word boundary.
        "a@x.comx",
        "a@x.comm",
        "a@x.com_",
        "a@x.com1",
        "a@x.com.",
        "a@x.com-",
        "a@x.com ",
        "a@x.com\n",
        // Only these five top-level domains count.
        "a@x.net",
        "a@x.io",
        "a@x.cn",
        "a@x.org",
        "a@x.invalid",
        "a@x.co",
        "a@x.dev",
        // A pattern that knows case.
        "A@X.COM",
        "a@Example.com",
        "a@GITHUB.com",
        // One match per @, and the local part is the whole run of word characters before it.
        "a@b@c.com",
        "xa@x.com",
        "a.b+c-d@x.io",
        "@x.com",
        "a@",
        "a",
        "@",
        // A refused address hides nothing: the next one may begin inside it.
        "a@example.com@b.com",
        "a@github.comx@y.com",
        "x.example.com@a.com",
        "a@example.com a@b.com",
        "a@example.com@a.example.org",
        // Not ASCII.
        "é@x.com",
        "a@é.com",
        "中@x.cn",
        "a@x.cöm",
    ]
    .iter()
    .map(|text| text.to_string())
    .collect();
    // Every string of up to five pieces from a set that holds the shapes.
    let pieces = [
        "a", "x", ".", "-", "+", "@", " ", "com", "example", "github",
    ];
    let mut shorter = vec![String::new()];
    for _ in 0..5 {
        let mut longer = Vec::new();
        for text in &shorter {
            for piece in pieces {
                longer.push(format!("{text}{piece}"));
            }
        }
        texts.extend(longer.iter().cloned());
        shorter = longer;
    }
    // And strings drawn from a wider set, from a fixed seed so that a failure can be read back.
    let words = [
        "a", "b", "x", ".", "-", "+", "_", "@", " ", "\"", "\n", "com", "org", "net", "io", "cn",
        "invalid", "example", "github", "users", "noreply", "é",
    ];
    let mut state: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..20_000 {
        let mut text = String::new();
        for _ in 0..1 + next() % 10 {
            text.push_str(words[(next() % words.len() as u64) as usize]);
        }
        texts.push(text);
    }

    for text in &texts {
        let want: Vec<(usize, &str)> = lookahead
            .find_iter(text)
            .flatten()
            .map(|found| (found.start(), found.as_str()))
            .collect();
        assert_eq!(personal_addresses(text), want, "on {text:?}");
    }
}

#[test]
fn the_address_scan_reads_a_file_dense_in_word_characters_to_its_end() {
    // The shape of experiments/rec-02/samples/real-harness-history.json before #481 cut its digests
    // to 16 digits: lines of a 64-digit digest. The lookahead pattern gave up part of the way
    // through such a file, and the scan read the error as "no address here" (#482). The address at
    // the end is the one it missed.
    let digest = "0123456789abcdef".repeat(5);
    let mut text = String::new();
    for line in 0..2000 {
        text.push_str("      \"gap-");
        text.push_str(&digest[line % 16..line % 16 + 64]);
        text.push_str("\": \"inbox\",\n");
    }
    text.push_str("  \"contact\": \"someone@gmail.com\"\n");
    let at = text.find("someone@gmail.com").expect("the address");
    let began = Instant::now();
    let found = personal_addresses(&text);
    let took = began.elapsed();
    assert_eq!(found, [(at, "someone@gmail.com")]);
    assert!(
        took < Duration::from_secs(20),
        "the address scan of {} bytes took {took:?}",
        text.len()
    );
}

/// What is wrong with the links in one Markdown file: a target that does not exist, or an anchor
/// that names no heading. External URLs and targets holding `<` placeholders are skipped.
fn broken_links(path: &Path, text: &str) -> Vec<String> {
    let link = pattern(r"\[[^\]\n]+\]\(([^)\s]+)\)");
    let mut problems = Vec::new();
    let without_blocks = pattern(r"(?s)```.*?```").replace_all(text, "").into_owned();
    for found in link.captures_iter(without_blocks.as_str()).flatten() {
        let target = &found[1];
        let (file, anchor) = target.split_once('#').unwrap_or((target, ""));
        let elsewhere = pattern(r"^[a-z][a-z0-9+.-]*:");
        if elsewhere.is_match(file).unwrap_or(false) || target.contains('<') {
            continue;
        }
        let document = if file.is_empty() {
            path.to_path_buf()
        } else {
            path.parent().unwrap_or(path).join(file)
        };
        if !document.exists() {
            problems.push(format!("{} → {target}", relative(path)));
        } else if !anchor.is_empty() && document.to_string_lossy().ends_with(".md") {
            let anchors = anchors_of(&read(&document));
            if !anchors.contains(anchor) {
                problems.push(format!("{} → {target} (no such heading)", relative(path)));
            }
        }
    }
    problems
}

#[test]
fn links_between_documents_resolve() {
    let mut problems = Vec::new();
    for path in shipped_files() {
        if !path.to_string_lossy().ends_with(".md") {
            continue;
        }
        problems.extend(broken_links(&path, &read(&path)));
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn the_link_checker_catches_a_broken_target_and_a_missing_heading() {
    let dir = root().join("docs");
    let path = dir.join("concepts.md");
    assert!(broken_links(&path, "[ok](cli.md)").is_empty());
    let broken = broken_links(
        &path,
        "[gone](no-such-page.md) and [anchor](cli.md#no-such-heading)",
    );
    assert_eq!(broken.len(), 2, "{broken:?}");
    assert!(broken[0].ends_with("→ no-such-page.md"), "{broken:?}");
    assert!(broken[1].contains("(no such heading)"), "{broken:?}");
    // A link inside a code fence is not a link.
    assert!(broken_links(&path, "```\n[gone](no-such-page.md)\n```").is_empty());
    let _ = path;
}

#[test]
fn anchors_are_computed_the_way_the_forge_does() {
    let text = "# Title\n## Notify: reaching the human\n## `harness x` — operations\n## Same\n## Same\n```\n# not a heading\n```\n";
    let anchors = anchors_of(text);
    let want: BTreeSet<String> = [
        "title",
        "notify-reaching-the-human",
        "harness-x--operations",
        "same",
        "same-1",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    assert_eq!(anchors, want);
}

// --- playbooks and templates, as the binary prints them ---------------------------------------------

fn front_matter(text: &str) -> (BTreeMap<String, String>, String) {
    let front = pattern(r"(?s)\A---\n(.*?)\n---\n");
    let found = front
        .captures(text)
        .expect("the front matter pattern")
        .unwrap_or_else(|| panic!("no front matter in {:?}", text.lines().next()));
    let fields = found[1]
        .lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_string(), value.trim().to_string()))
        .collect();
    (
        fields,
        text[found.get(0).expect("the whole match").end()..].to_string(),
    )
}

#[test]
fn every_playbook_is_listed_and_prints() {
    let scratch = Scratch::new();
    let (code, listing, err) = scratch.run(&["playbook"]);
    assert_eq!(code, 0, "{err}");
    let mut pages: Vec<PathBuf> = std::fs::read_dir(root().join("rust/data/playbooks"))
        .expect("the playbooks")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.to_string_lossy().ends_with(".md"))
        .collect();
    pages.sort();
    for path in pages {
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        let (fields, body) = front_matter(&read(&path));
        assert_eq!(fields["name"], stem, "{stem}.md");
        assert!(
            listing.contains(&stem),
            "`harness playbook` does not list {stem}:\n{listing}"
        );
        assert!(
            listing.contains(fields["title"].trim()),
            "`harness playbook` does not give {stem}'s title:\n{listing}"
        );
        let (code, out, err) = scratch.run(&["playbook", &stem]);
        assert_eq!(code, 0, "`harness playbook {stem}`: {err}");
        assert_eq!(
            out.trim(),
            body.trim(),
            "the page is printed without its front matter"
        );
    }
}

#[test]
fn a_playbook_can_be_found_by_a_word_from_its_title() {
    let scratch = Scratch::new();
    let (code, out, err) = scratch.run(&["playbook", "rca"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.to_lowercase().contains("root cause"), "{out}");
}

#[test]
fn an_unknown_playbook_lists_the_ones_that_exist() {
    let scratch = Scratch::new();
    let (code, out, err) = scratch.run(&["playbook", "astrology"]);
    assert_eq!(code, 1, "{out}");
    assert!(err.contains("priority"), "{err}");
}

#[test]
fn every_template_is_listed_and_prints() {
    let scratch = Scratch::new();
    let (code, listing, err) = scratch.run(&["template"]);
    assert_eq!(code, 0, "{err}");
    let mut pages: Vec<PathBuf> = std::fs::read_dir(root().join("rust/data/templates"))
        .expect("the templates")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.to_string_lossy().ends_with(".md"))
        .collect();
    pages.sort();
    for path in pages {
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        assert!(
            listing.contains(&stem),
            "`harness template` does not list {stem}:\n{listing}"
        );
        let (code, out, err) = scratch.run(&["template", &stem]);
        assert_eq!(code, 0, "`harness template {stem}`: {err}");
        assert_eq!(out.trim(), read(&path).trim());
    }
}

#[test]
fn every_playbook_says_when_to_load_it_and_how_to_practise_it() {
    let mut pages: Vec<PathBuf> = std::fs::read_dir(root().join("rust/data/playbooks"))
        .expect("the playbooks")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.to_string_lossy().ends_with(".md"))
        .collect();
    pages.sort();
    for path in pages {
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        let (fields, body) = front_matter(&read(&path));
        assert!(
            fields
                .get("load_when")
                .map_or(0, |when| when.chars().count())
                > 20,
            "{stem}: say when this page is worth loading"
        );
        assert!(
            body.starts_with(&format!("# {}", fields["title"])),
            "{stem}: the page opens with its title"
        );
        assert!(
            body.contains("`harness "),
            "{stem}: a playbook names the commands that put it into practice"
        );
    }
}

// --- the examples: promises the README makes ------------------------------------------------------

#[test]
fn the_examples_are_what_their_readme_lists_and_they_load() {
    let examples = root().join("examples");
    let link = pattern(r"\]\(([\w.-]+)\)");
    let editions = ["README.md", "README.zh-CN.md"];
    let mut present = BTreeSet::new();
    let mut tomls = 0;
    let mut scripts = 0;
    for entry in std::fs::read_dir(&examples).expect("the examples") {
        let path = entry.expect("an example").path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if editions.contains(&name.as_str()) {
            continue;
        }
        present.insert(name.clone());
        if name.ends_with(".toml") {
            let text = read(&path);
            toml::from_str::<toml::Value>(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
            tomls += 1;
        } else if name.ends_with(".sh") {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(&path).unwrap().permissions().mode();
                assert!(mode & 0o111 != 0, "{name} is not executable");
            }
            let check = Command::new("sh")
                .arg("-n")
                .arg(&path)
                .output()
                .expect("sh runs");
            assert!(
                check.status.success(),
                "{name} is not valid POSIX shell: {}",
                String::from_utf8_lossy(&check.stderr)
            );
            scripts += 1;
        }
    }
    for edition in editions {
        let readme = read(&examples.join(edition));
        let listed: BTreeSet<String> = link
            .captures_iter(readme.as_str())
            .flatten()
            .map(|found| found[1].to_string())
            .filter(|name| !editions.contains(&name.as_str()))
            .collect();
        assert_eq!(
            listed, present,
            "examples/{edition} and the directory disagree"
        );
    }
    assert!(
        tomls >= 4 && scripts >= 2,
        "{tomls} TOML files, {scripts} scripts"
    );
}

#[test]
fn disposable_worktrees_do_not_accumulate_compiler_sessions() {
    let manifest = include_str!("../Cargo.toml")
        .parse::<toml::Table>()
        .unwrap();
    for profile in ["dev", "test"] {
        assert_eq!(
            manifest["profile"][profile]["incremental"].as_bool(),
            Some(false),
            "{profile} builds must opt in to persistent incremental state"
        );
    }
}

/// One entry of a changelog: the words in bold that open its line, or the whole line when it opens
/// with none. Continuation lines are indented, so only a line that starts a bullet is an entry.
fn changelog_entries(text: &str) -> Vec<(String, Vec<String>)> {
    let mut sections: Vec<(String, Vec<String>)> = Vec::new();
    for line in text.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            sections.push((heading.trim().to_string(), Vec::new()));
        } else if let Some(entry) = line.strip_prefix("- ") {
            let title = entry
                .strip_prefix("**")
                .and_then(|rest| rest.split_once("**").map(|(title, _)| title.to_string()))
                .unwrap_or_else(|| entry.trim().to_string());
            if let Some((_, entries)) = sections.last_mut() {
                entries.push(title);
            }
        }
    }
    sections
}

/// What is wrong with one changelog: an entry listed twice in a section, or one that sits under
/// `[Unreleased]` although a release already carried it away.
fn changelog_problems(text: &str) -> Vec<String> {
    let sections = changelog_entries(text);
    let Some((_, unreleased)) = sections.iter().find(|(name, _)| name == "[Unreleased]") else {
        return vec!["no [Unreleased] section".to_string()];
    };
    let unreleased: BTreeSet<&String> = unreleased.iter().collect();
    let mut problems = Vec::new();
    for (name, entries) in &sections {
        let mut seen = BTreeSet::new();
        for entry in entries {
            if !seen.insert(entry) {
                problems.push(format!("{name} lists \"{entry}\" twice"));
            }
        }
        if name == "[Unreleased]" {
            continue;
        }
        for released in entries {
            if unreleased.contains(released) {
                problems.push(format!(
                    "\"{released}\" is under [Unreleased] although {name} released it"
                ));
            }
        }
    }
    problems
}

// A release moves the entries under `[Unreleased]` into a dated section. A branch open across that
// release conflicts in both files, and keeping both sides of the conflict copies the released
// entries back under `[Unreleased]`, where they sit a second time — ten of them, in both languages,
// on a branch that reached review. Nobody reads a hundred lines of changelog to notice. This does.
#[test]
fn no_changelog_entry_is_listed_twice() {
    for file in ["CHANGELOG.md", "CHANGELOG.zh-CN.md"] {
        let problems = changelog_problems(&read(&root().join(file)));
        assert!(
            problems.is_empty(),
            "{file}:\n  {}\nA release moved those entries: take main's [Unreleased] list and put \
             your own line on top of it, rather than keeping both sides of the conflict.",
            problems.join("\n  ")
        );
    }
}

#[test]
fn the_changelog_checker_catches_a_released_entry_copied_back() {
    let copied_back = "\
## [Unreleased]

### Added

- **A new thing.** What it does.
- **An older thing.** Released in 0.2.8 and copied back by a merge.

## [0.2.8] - 2026-12-24

### Added

- **An older thing.** Released in 0.2.8 and copied back by a merge.
";
    let problems = changelog_problems(copied_back);
    assert_eq!(
        problems,
        vec![
            "\"An older thing.\" is under [Unreleased] although [0.2.8] - 2026-12-24 released it"
                .to_string()
        ],
        "the checker missed an entry copied back under [Unreleased]"
    );
    let twice = "\
## [Unreleased]

### Added

- **A new thing.** Written once.
- **A new thing.** And again, by a merge that kept both sides.
";
    assert_eq!(
        changelog_problems(twice),
        vec!["[Unreleased] lists \"A new thing.\" twice".to_string()],
        "the checker missed an entry written twice in one section"
    );
    assert!(
        changelog_problems("## [Unreleased]\n\n- **One thing.** Once.\n").is_empty(),
        "the checker complains about a sound changelog"
    );
}

// An entry is written in both languages or in neither: a reader of one of them should not have to
// read the other to learn what changed. The two files are compared by shape, not by wording.
#[test]
fn both_changelogs_carry_the_same_entries() {
    let english = changelog_entries(&read(&root().join("CHANGELOG.md")));
    let chinese = changelog_entries(&read(&root().join("CHANGELOG.zh-CN.md")));
    let names: Vec<&String> = english.iter().map(|(name, _)| name).collect();
    let translated: Vec<&String> = chinese.iter().map(|(name, _)| name).collect();
    assert_eq!(
        names, translated,
        "the two changelogs list different versions, or list them in a different order"
    );
    for ((name, entries), (_, translated)) in english.iter().zip(chinese.iter()) {
        assert_eq!(
            entries.len(),
            translated.len(),
            "{name} has {} entries in CHANGELOG.md and {} in CHANGELOG.zh-CN.md",
            entries.len(),
            translated.len()
        );
    }
}

/// The share `M2` quotes is the constant that caps further checks. The page now carries a measured
/// basis for that figure ([`experiments/m2-checks-share`]), and every number beside it -- where the
/// share binds, what it admits -- was derived from this constant. If `CHECKS_SHARE` moves and the
/// pages do not, the basis is quietly describing a share the code no longer uses.
#[test]
fn both_editions_of_m2_quote_the_share_the_code_caps_further_checks_with() {
    let share = format!("{}%", harness::clock::CHECKS_SHARE);
    for page in [
        "M2-verification-depth.md",
        "M2-verification-depth.zh-CN.md",
        "A9-time-sense.md",
        "A9-time-sense.zh-CN.md",
    ] {
        let text = read(&requirements().join(page));
        assert!(
            text.contains(&share),
            "{page}: names no {share}, the share `clock::CHECKS_SHARE` caps further checks with"
        );
    }
}

/// An evidence id written where other people will read it — a pull request, an issue, a handoff
/// another machine opens — is worth nothing to them unless the record itself left this machine.
/// Both editions of H2 must say so, and must say what to write instead.
#[test]
fn both_editions_of_h2_say_an_evidence_id_cited_elsewhere_is_worth_the_records_reach() {
    for (page, hazard, remedy) in [
        (
            "H2-evidence-retention.md",
            "only as good as the record's reach",
            "Quote the line from the run",
        ),
        (
            "H2-evidence-retention.zh-CN.md",
            "只值它那条记录能走多远",
            "把运行里的那一行",
        ),
    ] {
        let text = read(&requirements().join(page));
        assert!(
            text.contains(hazard),
            "{page}: does not say that an evidence id cited off this machine is only as good as \
             the record's reach"
        );
        assert!(
            text.contains(remedy),
            "{page}: does not say to quote the line from the run instead of, or as well as, \
             naming the id"
        );
    }
}

#[test]
fn test_report_handoff_is_available_in_the_binary() {
    let scratch = Scratch::new();
    for (command, required) in [
        (
            "template",
            &[
                "**Exit**",
                "**Release advice**",
                "**Execution**",
                "LogID",
                "Retries",
                "Snapshot",
            ][..],
        ),
        (
            "playbook",
            &[
                "harness template test-report",
                "BLOCKED",
                "screenshot",
                "HTTP / RPC",
                "execution record",
                "A warning never completes handoff",
                "Stable reproduction is optional",
            ][..],
        ),
    ] {
        let (code, out, err) = scratch.run(&[command, "test-report"]);
        assert_eq!(code, 0, "{err}");
        for field in required {
            assert!(out.contains(field), "{command} missing {field}");
        }
    }
}

#[test]
fn structured_report_checks_handoff_separately_from_release() {
    let scratch = Scratch::new();
    let (code, draft, err) = scratch.run(&["report", "test", "init"]);
    assert_eq!(code, 0, "{err}");
    let path = scratch.dir.join("report.toml");
    let file = path.to_str().unwrap();
    std::fs::write(&path, &draft).unwrap();
    let (code, out, err) = scratch.run(&["report", "test", "check", file]);
    assert_eq!(code, 2, "{out} {err}");
    assert!(out.contains("undetermined"));
    let facts = r#"
build = "rc1"
environment = "UAT"
round = "1"
changes = "baseline"
advice = "delay"
reason = "duplicate refund"
reviewed = true
[[cases]]
id = "C1"
scope = "Refund"
required = true
status = "FAIL"
scenarios = ["api"]
expected = "one refund"
observed = "two refunds"
steps = "send the callback twice"
owner = "Payments"
action = "deduplicate callbacks"
retest = "one ledger entry after replay"
review = "after fix"
request = "POST callback"
response = "200 OK"
log = "https://example.org/log/abc"
"#;
    std::fs::write(&path, facts).unwrap();
    for action in ["check", "render"] {
        let (code, out, err) = scratch.run(&["report", "test", action, file]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(out.contains("unmet") && out.contains("delay"));
        if action == "render" {
            assert!(out.contains("https://example.org/log/abc"));
        }
    }
    std::fs::write(&path, facts.replace("https://example.org/log/abc", "abc")).unwrap();
    let (code, out, _) = scratch.run(&["report", "test", "check", file]);
    assert_eq!(code, 2);
    assert!(out.contains("C1") && out.contains("log"));
}

#[test]
fn report_charts_keep_infra_evidence_on_the_right_case() {
    let s = Scratch::new();
    let p = s.dir.join("sample.toml");
    let file = p.to_str().unwrap();
    let sample = include_str!("../data/test-report-example.toml");
    std::fs::write(&p, sample).unwrap();
    for mode in ["render", "html"] {
        let (code, body, err) = s.run(&["report", "test", mode, file]);
        assert_eq!(code, 0, "{body} {err}");
        for needle in [
            "R-02",
            "demo-refund",
            "demo-callback",
            "https://example.org/traces/t-42",
            "BLOCKED",
            "PASS",
        ] {
            assert!(body.contains(needle), "{mode} missing {needle}");
        }
        if mode == "html" {
            assert!(body.contains("<table") && body.contains("<details"));
        } else {
            assert!(body.contains("|---") && body.contains('█'));
        }
    }
    std::fs::write(
        &p,
        sample.replace("https://example.org/traces/t-42", "https://example.org/"),
    )
    .unwrap();
    let (code, body, _) = s.run(&["report", "test", "check", file]);
    assert_eq!(code, 2);
    assert!(body.contains("R-02") && body.contains("trace"));
    std::fs::write(&p, sample.replace("kind = \"trace\"", "kind = \"gateway\"")).unwrap();
    let (code, body, _) = s.run(&["report", "test", "check", file]);
    assert_eq!(code, 2);
    assert!(body.contains("missing infra trace"));
    std::fs::write(&p, sample.replace("demo-callback", "<script>BAD</script>")).unwrap();
    let (_, html, _) = s.run(&["report", "test", "html", file]);
    assert!(!html.contains("<script>BAD"));
    assert!(html.contains("&lt;script&gt;BAD"));
}

#[test]
fn report_agent_routes_repairs_and_preserves_last_good_output() {
    let s = Scratch::new();
    let goal = "退款 RPC 重复回调 资金流水";
    let run = |args: &[&str]| {
        let mut command = vec!["report", "test"];
        command.extend_from_slice(args);
        s.run(&command)
    };
    let parse = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
    let (code, guide, err) = run(&["guide", goal]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(parse(&guide)["routes"].as_array().unwrap().len(), 3);
    assert!(parse(&run(&["guide", "write report"]).1)["clarify"].is_string());
    let (code, draft, err) = run(&["init", goal]);
    assert_eq!(code, 0, "{err}");
    let source = s.dir.join("input.toml");
    let file = source.to_str().unwrap();
    let target = s.dir.join("review.html");
    let output = target.to_str().unwrap();
    std::fs::write(file, &draft).unwrap();
    let toml: toml::Value = toml::from_str(&draft).unwrap();
    let case = &toml["cases"][0];
    for field in ["request", "execution", "before", "after"] {
        assert_eq!(case[field].as_str(), Some(""));
    }
    assert!(case.get("capture").is_none());
    let (code, result, _) = run(&["validate", file]);
    assert_eq!(code, 2);
    assert!(parse(&result)["diagnostics"][0]["repair"].is_string());
    let demo = include_str!("../data/test-report-example.toml");
    std::fs::write(file, demo).unwrap();
    assert_eq!(run(&["deliver", file, output]).0, 2);
    assert!(!target.exists());
    let fixture = demo.replace("example.org", "fixture.invalid");
    std::fs::write(file, &fixture).unwrap();
    let validated = parse(&run(&["validate", file]).1);
    assert_eq!(run(&["deliver", file, output, "stale"]).0, 2);
    assert!(!target.exists());
    let sha = validated["source_sha256"].as_str().unwrap();
    let (code, receipt, err) = run(&["deliver", file, output, sha]);
    assert_eq!(code, 0, "{receipt} {err}");
    let saved = std::fs::read_to_string(output).unwrap();
    let receipt = parse(&receipt);
    assert_eq!(validated["source_sha256"], receipt["source_sha256"]);
    assert_eq!(
        receipt["artifact"]["sha256"],
        harness::util::digest(&saved, 64)
    );
    for bad in [draft, "broken = [".to_string()] {
        std::fs::write(file, bad).unwrap();
        assert_eq!(run(&["deliver", file, output]).0, 2);
        assert_eq!(std::fs::read_to_string(output).unwrap(), saved);
    }
    std::fs::write(file, fixture).unwrap();
    std::fs::write(output, "unrelated").unwrap();
    assert_ne!(run(&["deliver", file, output]).0, 0);
    assert_eq!(std::fs::read_to_string(output).unwrap(), "unrelated");
}
