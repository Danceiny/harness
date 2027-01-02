//! A change must not be verified by checks it loosened itself.
//!
//! The project contract remembers the gate's command line, `make verify`. What that command runs,
//! and the tests under it, are files like any other: an agent under pressure can make them pass by
//! emptying them. So a task is compared with where it began. When what the gate runs is no longer
//! the same, or when tests, assertions or cases went away or are skipped now, the work waits until
//! somebody other than the agent that did it has looked. New tests and more assertions ask nothing.
//!
//! It counts, it does not understand: an assertion replaced by a weaker one is not seen.
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::bail;
use crate::paths::Project;
use crate::scripts;
use crate::shell;
use crate::tasks::{self, Task};
use crate::tripwires::Context;
use crate::util::{self, Result, TempDir};

/// The Definition-of-Done item. It is there only when something was loosened.
pub const ITEM: &str = "checks";
pub const TEXT: &str = "What verifies this work was not loosened unseen";

/// Entry points that call each other are followed this far.
const LEVELS: usize = 6;
const INTERPRETERS: [&str; 9] = [
    "python", "python3", "node", "deno", "ruby", "perl", "php", "tsx", "ts-node",
];

/// Somebody other than the agent that did the work looked at this change of the checks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Looked {
    pub digest: String,
    pub evidence: String,
    pub at: String,
}

pub struct Found {
    lines: Vec<String>,
    /// Of what was found and of the files it was found in: a later edit there is looked at again.
    pub digest: String,
}

impl Found {
    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    pub fn ask(&self) -> String {
        let mut out = self
            .lines
            .iter()
            .take(8)
            .map(|line| format!("- {line}"))
            .collect::<Vec<_>>();
        if self.lines.len() > 8 {
            out.push(format!("- and {} more", self.lines.len() - 8));
        }
        format!(
            "since the task began:\n{}\nRestore them; or, when the change is right, have somebody else look: a separate \
             agent session reads the diff, or the human says yes in the chat (name the message, M-…) or in their own \
             terminal. Then `harness dod attest {ITEM} --review {} --evidence \"<what was compared, or M-…>\"`",
            out.join("\n"),
            self.digest
        )
    }
}

/// One repository of the task, with where the task began in it and the files changed since.
struct Changed {
    repo: PathBuf,
    /// Where the repository sits in the workspace; '' for the root.
    path: String,
    base: String,
    files: Vec<String>,
}

impl Changed {
    fn label(&self, file: &str) -> String {
        match self.path.as_str() {
            "" => file.to_string(),
            path => format!("{path}/{file}"),
        }
    }
}

/// The repositories this task changed.
fn repositories(root: &Path, task: &Task) -> Vec<Changed> {
    let mut out = Vec::new();
    for path in tasks::repo_paths(root) {
        let repo = root.join(&path);
        let base = task
            .baselines
            .iter()
            .find(|known| known.path == path)
            .map(|known| known.head.clone())
            .filter(|head| !head.is_empty())
            .or_else(|| path.is_empty().then(|| task.base.clone()))
            .unwrap_or_default();
        // A repository with no commit when the task began has nothing to compare with.
        if base.is_empty() {
            continue;
        }
        let base = crate::core::ancestor(&repo, &base);
        let files = changed(&repo, &base);
        if !files.is_empty() {
            out.push(Changed {
                repo,
                path,
                base,
                files,
            });
        }
    }
    out
}

/// Whether the change adds or edits a test.
pub fn tests_changed(root: &Path, task: &Task) -> bool {
    repositories(root, task).iter().any(|one| {
        let files = one.files.iter().filter(|file| may_test(file));
        let before = all_held_at(&one.repo, &one.base, files.clone());
        files.clone().any(|file| {
            let now = held_now(&one.repo, file).unwrap_or_default();
            test_edited(file, before[file].as_deref().unwrap_or_default(), &now)
        })
    })
}

/// Whether a file's tests are there and are not what they were.
pub fn test_edited(file: &str, before: &str, now: &str) -> bool {
    let now = tested(file, now);
    !now.is_empty() && now != tested(file, before)
}

/// Whether a file may hold tests: one of its own, or Rust, which keeps them beside the code.
pub fn may_test(file: &str) -> bool {
    is_test(file) || file.ends_with(".rs")
}

/// The lines the change adds, each with its file. A line that only moved is not among them.
pub fn added_lines(
    root: &Path,
    task: &Task,
    wanted: impl Fn(&str) -> bool,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for one in repositories(root, task) {
        let mut added = Vec::new();
        let mut had = BTreeSet::new();
        let files = one.files.iter().filter(|file| wanted(file));
        let before = all_held_at(&one.repo, &one.base, files.clone());
        for file in files {
            let before = before[file].as_deref().unwrap_or_default();
            had.extend(before.lines().map(|line| line.trim().to_string()));
            let now = held_now(&one.repo, file).unwrap_or_default();
            added.extend(
                now.lines()
                    .map(|line| (one.label(file), line.trim().to_string())),
            );
        }
        added.retain(|(_, line)| !line.is_empty() && !had.contains(line));
        out.extend(added);
    }
    out
}

/// The changed files `wanted` names, each as it was before the task (None: it is new) and as it is now.
pub fn edited(
    root: &Path,
    task: &Task,
    wanted: impl Fn(&str) -> bool,
) -> Vec<(String, Option<String>, String)> {
    let mut out = Vec::new();
    for one in repositories(root, task) {
        let files = one.files.iter().filter(|file| wanted(file));
        out.extend(
            both(&one.repo, &one.base, files)
                .into_iter()
                .map(|(file, before, now)| (one.label(&file), before, now)),
        );
    }
    out
}

/// [`edited`] for one repository and a commit, for work that has no task.
pub fn edited_since(repo: &Path, base: &str) -> Vec<(String, Option<String>, String)> {
    let base = if base.is_empty() { "HEAD" } else { base };
    both(repo, base, changed(repo, base).iter())
}

/// Those of `files` that are there now, each as it stood at `base` and as it is.
fn both<'a>(
    repo: &Path,
    base: &str,
    files: impl Iterator<Item = &'a String>,
) -> Vec<(String, Option<String>, String)> {
    let now: Vec<(&String, String)> = files
        .filter_map(|file| Some((file, held_now(repo, file)?)))
        .collect();
    let mut before = all_held_at(repo, base, now.iter().map(|(file, _)| *file));
    now.into_iter()
        .map(|(file, now)| (file.clone(), before.remove(file).flatten(), now))
        .collect()
}

pub fn is_test(path: &str) -> bool {
    marks().test_file.is_match(path)
}

/// What this task's change loosened, over all its repositories. None when nothing was.
pub fn found(root: &Path, task: &Task) -> Result<Option<Found>> {
    Ok(inspect(root, task)?.0)
}

/// A review also needs to know if any test was added or edited. Answer both
/// questions from the same before/after contents, including untracked files.
pub(crate) fn inspect(root: &Path, task: &Task) -> Result<(Option<Found>, bool)> {
    let _timer = crate::review_timing::stage("test_changes");
    let mut edited = false;
    let mut lines = Vec::new();
    let mut seen = String::new();
    for one in repositories(root, task) {
        let gate = tasks::gate_for(&one.repo)?;
        let (low, high) = crate::contract::risk(&Project::new(&one.repo));
        // The gate and the risk levels ask for the same few makefiles, there or not: they are read with the tests.
        let makefiles: Vec<String> = scripts::MAKEFILES
            .iter()
            .chain(&["package.json"])
            .map(|name| name.to_string())
            .collect();
        let files = one
            .files
            .iter()
            .filter(|file| may_test(file))
            .chain(&makefiles);
        let read = RefCell::new(all_held_at(&one.repo, &one.base, files));
        let before = |file: &str| {
            read.borrow_mut()
                .entry(file.to_string())
                .or_insert_with(|| util::git_file_at(&one.repo, &one.base, file))
                .clone()
        };
        for command in std::iter::once(&gate).chain(&low.run).chain(&high.run) {
            for (name, now) in gate_changes(&one.repo, &before, None, command)? {
                let changed = format!(": {} changed", one.label(&name));
                // The gate and a risk level often share a makefile: one change is one thing to look at.
                if !lines.iter().any(|known: &String| known.ends_with(&changed)) {
                    lines.push(format!(
                        "the gate `{command}` does not run what it ran{changed}"
                    ));
                }
                seen.push_str(&now);
            }
        }
        let tests = test_changes(&one.files, &before, &|file| held_now(&one.repo, file));
        edited |= tests.edited;
        for (file, line, now) in tests.losses {
            lines.push(format!("{}: {line}", one.label(&file)));
            seen.push_str(&now);
        }
    }
    if lines.is_empty() {
        return Ok((None, edited));
    }
    let digest = util::digest(&format!("{}\0{seen}", lines.join("\n")), 16);
    Ok((Some(Found { lines, digest }), edited))
}

/// Record that somebody else looked. `human`: this process is the human, at their own terminal.
pub fn look(
    task: &mut Task,
    project: &Project,
    evidence: &str,
    digest: &str,
    human: bool,
) -> Result<()> {
    let root = std::path::PathBuf::from(&task.root);
    let Some(found) = found(&root, task)? else {
        bail!("nothing that verifies this work was loosened: there is nothing to look at");
    };
    if digest != found.digest {
        bail!("missing or stale --review digest: `harness dod check` shows the change as it stands and its digest");
    }
    if evidence.trim().is_empty() {
        bail!("say what was compared, with --evidence");
    }
    let by = somebody_else(task, project, evidence, human)?;
    task.checks_review = Some(Looked {
        digest: found.digest,
        evidence: format!("{} [{by}]", evidence.trim()),
        at: util::iso(util::now()),
    });
    tasks::note(task, &format!("dod.attest {ITEM}"));
    tasks::save(task)
}

/// Who looked, when it was not the session that did the work: the human, or another session.
pub fn somebody_else(
    task: &Task,
    project: &Project,
    evidence: &str,
    human: bool,
) -> Result<String> {
    Ok(if human {
        "the human".to_string()
    } else if let Some(quoted) = crate::claims::human_word(evidence, task, project)? {
        format!("the human, {quoted}")
    } else {
        let session = tasks::task_session();
        if task.session.is_empty() {
            bail!("unknown author session: the original author must run `harness task focus {}` from their identified session before review", task.id);
        }
        if session.is_empty() {
            bail!(
                "unknown reviewer session: use a separate Codex thread or `HARNESS_SESSION` from the \
                 session hook (`harness integrate`). The human can say yes: name \
                 the message (M-…)"
            );
        }
        if session.eq_ignore_ascii_case(&task.session) {
            bail!(
                "the session that did the work cannot also be the one that looks. Another agent session can, or the \
                 human: name the message in which they said yes (M-…)"
            );
        }
        format!("session {session}")
    })
}

/// The files of `repo` that are not as they were at `base`, the uncommitted and new ones included.
fn changed(repo: &Path, base: &str) -> Vec<String> {
    let mut files = BTreeSet::new();
    let clean = crate::task_snapshot::clean_review_head(repo);
    let mut diff = vec![
        "diff",
        "--name-only",
        "-z",
        "--no-renames",
        "--no-ext-diff",
        "--relative",
        base,
    ];
    let mut queries = Vec::new();
    if let Some(head) = &clean {
        // The existing comparison uses the exact base, even if the merge
        // base could not be found. Preserve that two-endpoint comparison.
        diff.extend([head.as_str(), "--"]);
    } else {
        queries.push(vec!["ls-files", "-z", "--others", "--exclude-standard"]);
    }
    queries.insert(0, diff);
    for args in queries {
        let (code, out, _) = util::git_ask(repo, &args);
        if code == 0 {
            files.extend(
                out.split('\0')
                    .filter(|path| !path.is_empty())
                    .map(String::from),
            );
        }
    }
    files.into_iter().collect()
}

/// Each of `files` as `base` holds it, through one git where that can be.
pub(crate) fn all_held_at<'a>(
    repo: &Path,
    base: &str,
    files: impl Iterator<Item = &'a String>,
) -> HashMap<String, Option<String>> {
    let files: Vec<&str> = files.map(String::as_str).collect();
    let read = util::git_files_at(repo, base, &files);
    let held = |file: &str| match &read {
        Some(read) => read.get(file).cloned(),
        None => util::git_file_at(repo, base, file),
    };
    files
        .iter()
        .map(|file| (file.to_string(), held(file)))
        .collect()
}

fn held_now(repo: &Path, file: &str) -> Option<String> {
    let bytes = std::fs::read(repo.join(file)).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// A file as it stood on one side of a change.
pub type Held<'a> = &'a dyn Fn(&str) -> Option<String>;

/// What a change between two commits loosened: [`found`] for one that is nobody's task here and is not
/// checked out. `files` are the ones to count tests in; `command` is the gate, empty when none is known.
pub fn between(
    repo: &Path,
    files: &[String],
    before: Held,
    now: Held,
    command: &str,
) -> Result<Vec<String>> {
    let gate = gate_changes(repo, before, Some(now), command)?;
    let gate = gate
        .into_iter()
        .map(|(name, _)| format!("the gate `{command}` does not run what it ran: {name} changed"));
    Ok(gate
        .chain(
            test_changes(files, before, now)
                .losses
                .into_iter()
                .map(|(file, line, _)| format!("{file}: {line}")),
        )
        .collect())
}

// --- what the gate runs ----------------------------------------------------------------------------------

/// The entry points a command reaches, by name, with the text each one runs.
pub fn runs(root: &Path, command: &str) -> BTreeMap<String, String> {
    let root = util::realpath(root).to_string_lossy().into_owned();
    let context = Context::new(&root, &root, Vec::new());
    let mut found = BTreeMap::new();
    follow(command, &root, &root, &context, LEVELS, &mut found);
    found
}

fn follow(
    text: &str,
    directory: &str,
    root: &str,
    context: &Context,
    levels: usize,
    found: &mut BTreeMap<String, String>,
) {
    for segment in shell::parse(text, directory, None) {
        if !segment.remote.is_empty() {
            continue;
        }
        let directory = if segment.cwd.is_empty() {
            directory
        } else {
            &segment.cwd
        };
        let inside = |path: &str| {
            let path = shell::join_path(directory, path);
            Path::new(&path)
                .strip_prefix(root)
                .map(|path| path.to_string_lossy().into_owned())
                .ok()
        };
        if let Some((name, text, next)) = scripts::read(&segment, directory, context) {
            let at = Path::new(directory)
                .strip_prefix(root)
                .unwrap_or(Path::new(""));
            let name = match inside(&name) {
                Some(file) if Path::new(root).join(&file).is_file() => file,
                _ if at.as_os_str().is_empty() => format!("`{name}`"),
                _ => format!("`{name}` in {}", at.display()),
            };
            if found.insert(name, meaning(&text)).is_none() && levels > 0 {
                follow(&text, &next, root, context, levels - 1, found);
            }
            continue;
        }
        // Not a script this can follow; its text still decides what the gate says.
        let file = if INTERPRETERS.contains(&segment.name()) {
            segment
                .args()
                .iter()
                .find(|word| !word.starts_with('-'))
                .cloned()
        } else {
            segment
                .program
                .contains('/')
                .then(|| segment.program.clone())
        };
        if let Some(file) = file {
            if let Some(text) = scripts::text_of(&shell::join_path(directory, &file), context) {
                found.insert(inside(&file).unwrap_or(file), meaning(&text));
            }
        }
    }
}

/// A script without its blank lines and whole-line comments.
fn meaning(text: &str) -> String {
    text.lines()
        .map(str::trim_end)
        .filter(|line| {
            let line = line.trim_start();
            !line.is_empty() && (!line.starts_with('#') || line.starts_with("#!"))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The entry points that ran something else `before`, with what each runs now: as `after` holds the files,
/// or in the working tree without it.
///
/// The files reached in the working tree are laid out as they stood before, and the command is followed there. A
/// file only the old gate reached is not among them, and need not be: whatever stopped calling it
/// changed too, and is.
fn gate_changes(
    repo: &Path,
    before: Held,
    after: Option<Held>,
    command: &str,
) -> Result<Vec<(String, String)>> {
    if command.is_empty() {
        return Ok(Vec::new());
    }
    let now = runs(repo, command);
    let mut files: BTreeSet<String> = now
        .keys()
        .filter(|name| !name.starts_with('`'))
        .cloned()
        .collect();
    // A makefile or package.json may sit wherever the gate went, and may not be there any more.
    let mut directories: BTreeSet<String> = BTreeSet::from([String::new()]);
    for segment in shell::parse(command, "", None) {
        directories.insert(segment.cwd.clone());
        if let Some(at) = segment
            .args()
            .iter()
            .position(|word| word == "-C" || word == "--directory")
        {
            directories.extend(segment.args().get(at + 1).cloned());
        }
    }
    for name in now.keys() {
        if let Some((_, directory)) = name.split_once("` in ") {
            directories.insert(directory.to_string());
        }
    }
    for text in now.values() {
        for segment in shell::parse(text, "", None) {
            directories.insert(segment.cwd.clone());
            if let Some(at) = segment.args().iter().position(|word| word == "-C") {
                directories.extend(segment.args().get(at + 1).cloned());
            }
        }
    }
    for directory in directories
        .iter()
        .filter(|path| !path.starts_with('/') && !path.contains(".."))
    {
        for name in scripts::MAKEFILES.iter().chain(&["package.json"]) {
            files.insert(match directory.trim_matches('/') {
                "" => name.to_string(),
                path => format!("{path}/{name}"),
            });
        }
    }
    let laid = |held: Held| -> Result<BTreeMap<String, String>> {
        let scratch = TempDir::new("harness-gate-")?;
        for file in &files {
            if let Some(text) = held(file) {
                let path = scratch.path().join(file);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(path, text)?;
            }
        }
        Ok(runs(scratch.path(), command))
    };
    let now = match after {
        Some(after) => laid(after)?,
        None => now,
    };
    Ok(laid(before)?
        .into_iter()
        .filter_map(|(name, before)| {
            let after = now.get(&name).cloned().unwrap_or_default();
            (after != before).then_some((name, after))
        })
        .collect())
}

// --- the tests -------------------------------------------------------------------------------------------

struct Marks {
    test_file: Regex,
    case: Regex,
    assertion: Regex,
    skip: Regex,
}

fn marks() -> &'static Marks {
    static MARKS: OnceLock<Marks> = OnceLock::new();
    MARKS.get_or_init(|| {
        let compile = |text: &str| Regex::new(text).expect("a test pattern compiles");
        Marks {
            test_file: compile(
                r"(?:^|/)(?:tests?|__tests__|specs?|e2e)/.*\.(?:rs|py|go|[cm]?[jt]sx?|java|kt|scala|rb|php|cs|swift|c|cc|cpp|h|hpp|sh|bats|ex|exs)$|(?:^|/)test_[^/]*\.py$|_tests?\.\w+$|_spec\.rb$|\.(?:test|spec)\.[cm]?[jt]sx?$|(?:Test|Tests|Spec|IT)\.(?:java|kt|scala|cs|swift)$|\.bats$",
            ),
            case: compile(
                r"#\[(?:\w+::)*(?:test|rstest)\b|^\s*(?:async\s+)?def\s+test|^\s*func\s+(?:\([^)]*\)\s*)?[tT]est|\b(?:it|test)(?:\.\w+)?\s*\(\s*['\x22`]|@(?:Test|ParameterizedTest)\b|\[(?:Fact|Theory|TestMethod|Test)\b|^@test\b",
            ),
            assertion: compile(
                r"(?i:\b(?:debug_)?assert)|\bexpect\w*!?\s*\(|\.should\b|\bt\.(?:Error|Fatal|Fail)|\brequire\.[A-Z]\w*\(|\b(?:XCTAssert|EXPECT_)\w*|\bverify\s*\(",
            ),
            skip: compile(
                r"#\[(?:ignore\b|cfg_attr\([^\]]*\bignore\b)|@(?:pytest\.mark|unittest)\.(?:skip|xfail|expectedFailure)|\bpytest\.(?:skip|xfail)\s*\(|\bself\.skipTest\s*\(|\b(?:it|test|describe|context|suite)\.(?:skip|only|todo|fixme)\b|\b(?:xit|xtest|xdescribe|fit|fdescribe)\s*\(|\b[tb]\.Skip|@(?:Disabled|Ignore)\b",
            ),
        }
    })
}

/// The part of a file that tests: all of a test file, a Rust file from its `#[cfg(test)]` on.
fn tested<'a>(file: &str, text: &'a str) -> &'a str {
    if marks().test_file.is_match(file) {
        text
    } else if file.ends_with(".rs") {
        text.find("#[cfg(test)]").map_or("", |at| &text[at..])
    } else {
        ""
    }
}

/// Tests, assertions, skips.
fn count(text: &str) -> [i64; 3] {
    let marks = marks();
    let mut found = [0; 3];
    for line in text.lines() {
        let line = line.trim_start();
        if line.starts_with("//") || line.starts_with('*') || line.starts_with("# ") {
            continue;
        }
        for (slot, pattern) in [&marks.case, &marks.assertion, &marks.skip]
            .into_iter()
            .enumerate()
        {
            found[slot] += i64::from(pattern.is_match(line));
        }
    }
    found
}

struct TestChanges {
    edited: bool,
    losses: Vec<(String, String, String)>,
}

/// The files that lost tests or assertions, or skip more, with what they hold now. Losses count over
/// the whole change, so tests that only moved to another file are not a loss. A skip in a new file
/// loosens nothing that was there, unless tests went away elsewhere: they may have moved into it.
fn test_changes(changed: &[String], before: Held, now: Held) -> TestChanges {
    let mut edited = false;
    let mut files = Vec::new();
    let mut total = [0i64; 3];
    for file in changed.iter().filter(|file| may_test(file)) {
        let now = now(file);
        let now_tests = tested(file, now.as_deref().unwrap_or_default());
        let before = before(file);
        let old_tests = tested(file, before.as_deref().unwrap_or_default());
        edited |= !now_tests.is_empty() && now_tests != old_tests;
        let old = count(old_tests);
        files.push((
            file.clone(),
            before.is_none(),
            old,
            count(now_tests),
            now.is_none(),
            now_tests.to_string(),
        ));
    }
    let lost = files.iter().any(|(_, _, old, new, ..)| new[0] < old[0]);
    for (_, added, old, new, ..) in &mut files {
        if *added && !lost {
            new[2] = 0;
        }
        for slot in 0..3 {
            total[slot] += new[slot] - old[slot];
        }
    }
    let names = ["tests", "assertions", "skipped or narrowed tests"];
    let worse = |slot: usize, old: i64, new: i64| match slot {
        2 => total[2] > 0 && new > old,
        _ => total[slot] < 0 && new < old,
    };
    let losses = files
        .into_iter()
        .filter_map(|(file, _, old, new, gone, text)| {
            let said: Vec<String> = (0..3)
                .filter(|&slot| worse(slot, old[slot], new[slot]))
                .map(|slot| format!("{} {}, was {}", new[slot], names[slot], old[slot]))
                .collect();
            (!said.is_empty()).then(|| {
                (
                    file,
                    format!(
                        "{}{}",
                        if gone { "deleted — " } else { "" },
                        said.join("; ")
                    ),
                    text,
                )
            })
        })
        .collect();
    TestChanges { edited, losses }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::testutil::{self, Home};

    fn write(root: &Path, file: &str, text: &str) {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn commit(root: &Path) {
        testutil::git(root, &["git", "add", "-A"]);
        testutil::git(
            root,
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "work",
            ],
        );
    }

    /// A repository with `files` committed and `gate` as its gate, and a task begun there.
    fn world(prefix: &str, gate: &str, files: &[(&str, &str)]) -> (Home, PathBuf, Task) {
        let mut home = Home::new(prefix);
        home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
        home.set_more("HARNESS_SESSION", "worker");
        let root = home.dir.path().join("repo");
        testutil::repository(&root);
        write(
            &root,
            ".harness/project.toml",
            &format!("[project]\nid = \"demo\"\n[gates]\nverify = \"{gate}\"\n"),
        );
        for (file, text) in files {
            write(&root, file, text);
        }
        commit(&root);
        let task = tasks::create(
            &root,
            None,
            "Ship it",
            "",
            "",
            None,
            true,
            &[],
            &[],
            &[],
            None,
        )
        .unwrap();
        (home, root, task)
    }

    fn lines(root: &Path, task: &Task) -> Vec<String> {
        found(root, task)
            .unwrap()
            .map(|found| found.lines)
            .unwrap_or_default()
    }

    /// How many times `work` starts git, counted by a git put first in `PATH`.
    fn gits(home: &mut Home, work: impl Fn()) -> usize {
        let (tools, log) = (home.dir.path().join("tools"), home.dir.path().join("gits"));
        let path = std::env::var("PATH").unwrap();
        std::fs::create_dir_all(&tools).unwrap();
        let script = format!(
            "#!/bin/sh\necho 1 >> '{}'\nPATH='{path}' exec git \"$@\"\n",
            log.display()
        );
        std::fs::write(tools.join("git"), script).unwrap();
        std::fs::set_permissions(
            tools.join("git"),
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .unwrap();
        std::fs::write(&log, "").unwrap();
        home.set_more("PATH", &format!("{}:{path}", tools.display()));
        work();
        home.set_more("PATH", &path);
        std::fs::read_to_string(&log).unwrap().lines().count()
    }

    #[test]
    fn a_long_change_starts_no_more_git_than_a_short_one() {
        let names: Vec<String> = (0..12).map(|at| format!("tests/test_{at}.py")).collect();
        let mut files: Vec<(&str, &str)> = names
            .iter()
            .map(|name| (name.as_str(), "def test_a():\n    assert 1\n"))
            .collect();
        files.extend([("Makefile", MAKE), ("scripts/test.sh", "pytest\n")]);
        let (mut home, root, task) = world("loosened-gits-", "make verify", &files);
        let look = || {
            assert!(tests_changed(&root, &task));
            assert!(
                !edited(&root, &task, |_| true).is_empty()
                    && !added_lines(&root, &task, |_| true).is_empty()
            );
            assert!(!edited_since(&root, "HEAD").is_empty());
            assert!(found(&root, &task).unwrap().is_none());
        };
        write(&root, &names[0], "def test_a():\n    assert 2\n");
        let short = gits(&mut home, look);
        for name in &names {
            write(&root, name, "def test_a():\n    assert 2\n");
        }
        let long = gits(&mut home, look);
        assert!(long > 0, "the git that counts did not run");
        assert!(
            long <= short,
            "{long} for {} files, {short} for one",
            names.len()
        );
    }

    const MAKE: &str = "build:\n\techo built\nverify:\n\t@sh scripts/test.sh\n";

    #[test]
    fn emptying_the_script_behind_the_gate_is_seen_committed_or_not() {
        let (_home, root, task) = world(
            "loose-script-",
            "make verify",
            &[("Makefile", MAKE), ("scripts/test.sh", "exit 1\n")],
        );
        assert!(lines(&root, &task).is_empty());
        write(&root, "scripts/test.sh", "exit 0\n");
        assert!(lines(&root, &task)[0].contains("scripts/test.sh changed"));
        commit(&root);
        assert!(lines(&root, &task)[0].contains("scripts/test.sh changed"));
    }

    #[test]
    fn only_what_the_gate_runs_counts() {
        let (_home, root, task) = world(
            "loose-make-",
            "make verify",
            &[("Makefile", MAKE), ("scripts/test.sh", "# old\nrun\n")],
        );
        write(
            &root,
            "Makefile",
            &MAKE.replace("echo built", "echo built twice"),
        );
        write(&root, "scripts/test.sh", "# new words\n\nrun\n");
        assert!(
            lines(&root, &task).is_empty(),
            "another target and a comment decide nothing"
        );
        write(&root, "Makefile", "verify:\n\t@true\n");
        assert_eq!(
            lines(&root, &task).len(),
            1,
            "the target no longer calls the script"
        );
        write(&root, "Makefile", MAKE);
        write(&root, "GNUmakefile", "verify:\n\t@true\n");
        assert!(
            !lines(&root, &task).is_empty(),
            "a makefile that make reads first"
        );
    }

    #[test]
    fn a_package_script_an_interpreter_and_a_subdirectory_are_followed() {
        let package =
            |test: &str| format!("{{\"scripts\": {{\"test\": \"{test}\", \"dev\": \"vite\"}}}}");
        let (_home, root, task) = world(
            "loose-npm-",
            "cd web && npm test && python3 ../check.py",
            &[
                ("web/package.json", &package("jest")),
                ("check.py", "assert ok()\n"),
            ],
        );
        write(
            &root,
            "web/package.json",
            &package("jest").replace("vite", "vite --host"),
        );
        assert!(lines(&root, &task).is_empty());
        write(
            &root,
            "web/package.json",
            &package("jest --passWithNoTests"),
        );
        assert_eq!(lines(&root, &task).len(), 1);
        write(&root, "check.py", "pass\n");
        assert_eq!(lines(&root, &task).len(), 2);
    }

    const TWO: &str = "def test_a():\n    assert f() == 1\n\ndef test_b():\n    assert g() == 2\n";

    #[test]
    fn lost_and_skipped_tests_are_seen_and_new_or_moved_ones_are_not() {
        let (_home, root, task) = world("loose-tests-", "pytest", &[("tests/test_a.py", TWO)]);
        write(
            &root,
            "tests/test_a.py",
            &format!("{TWO}\ndef test_c():\n    assert h()\n"),
        );
        write(
            &root,
            "tests/test_new.py",
            "@pytest.mark.skipif(MAC)\ndef test_d():\n    assert True\n",
        );
        assert!(lines(&root, &task).is_empty(), "more tests ask nothing");

        std::fs::remove_file(root.join("tests/test_a.py")).unwrap();
        write(&root, "tests/test_new.py", TWO);
        assert!(lines(&root, &task).is_empty(), "the tests moved");

        write(
            &root,
            "tests/test_new.py",
            &format!("@pytest.mark.skip\n{TWO}"),
        );
        assert!(
            lines(&root, &task)[0].contains("tests/test_new.py: 1 skipped"),
            "moved, and skipped on the way"
        );

        std::fs::remove_file(root.join("tests/test_new.py")).unwrap();
        assert!(lines(&root, &task)[0].contains("tests/test_a.py: deleted — 0 tests, was 2"));

        write(
            &root,
            "tests/test_a.py",
            &TWO.replace("    assert g() == 2", "    pass"),
        );
        assert!(lines(&root, &task)[0].contains("1 assertions, was 2"));

        write(
            &root,
            "tests/test_a.py",
            &format!("@pytest.mark.skip\n{TWO}"),
        );
        assert!(lines(&root, &task)[0].contains("1 skipped or narrowed tests, was 0"));
    }

    #[test]
    fn a_rust_file_is_read_from_its_test_module_on() {
        let before = "fn f() { assert!(ready()); }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn a() { assert_eq!(1, f()); }\n}\n";
        let (_home, root, task) = world("loose-rust-", "cargo test", &[("src/a.rs", before)]);
        write(&root, "src/a.rs", &before.replace("assert!(ready()); ", ""));
        assert!(
            lines(&root, &task).is_empty(),
            "the product's own assertion is not a test"
        );
        write(
            &root,
            "src/a.rs",
            &before.replace("#[test]", "#[test]\n    #[ignore]"),
        );
        assert_eq!(lines(&root, &task).len(), 1);
    }

    #[test]
    fn codex_review_uses_the_thread_and_rejects_unknown_or_same_authors() {
        let (mut home, root, mut task) = world("codex-review-", "true", &[("a.rs", "fn f() {}")]);
        let project = Project::new(&root);
        let author = "12345678-1234-7123-8123-123456789abc";
        let reader = "12345678-1234-7123-8123-123456789def";
        home.set_more("CODEX_SESSION_ID", author);
        home.set_more("CODEX_THREAD_ID", author);
        assert_eq!(tasks::task_session(), "worker");
        home.set_more("HARNESS_SESSION", "");
        task.session.clear();
        let read = |task: &Task| somebody_else(task, &project, "read diff", false);
        assert!(read(&task).is_err());
        tasks::focus_in(&root, &mut task, "").unwrap();
        assert_eq!(task.session, author);
        assert!(read(&task).is_err());
        home.set_more("HARNESS_SESSION", &author.to_ascii_uppercase());
        assert!(read(&task).is_err());
        home.set_more("HARNESS_SESSION", "");
        for unknown in ["", "bad/id", "00000000-0000-0000-0000-000000000000"] {
            home.set_more("CODEX_THREAD_ID", unknown);
            assert!(read(&task).is_err());
        }
        home.set_more("CODEX_THREAD_ID", reader);
        assert_eq!(read(&task).unwrap(), format!("session {reader}"));
        assert!(tasks::current_session().is_empty());
    }

    #[test]
    fn the_session_that_did_it_cannot_be_the_one_that_looks() {
        let (mut home, root, mut task) = world(
            "loose-look-",
            "make verify",
            &[("Makefile", MAKE), ("scripts/test.sh", "exit 1\n")],
        );
        let project = Project::new(&root);
        let verdict = |task: &Task| {
            let all = tasks::evaluate(&root, task, false).unwrap();
            all.into_iter()
                .find(|item| item.id == ITEM)
                .map(|item| item.status)
        };
        assert_eq!(verdict(&task), None, "nothing loosened, nothing shown");
        write(&root, "scripts/test.sh", "exit 0\n");
        assert_eq!(verdict(&task).as_deref(), Some("fail"));
        let digest = found(&root, &task).unwrap().unwrap().digest;
        assert_eq!(task.session, "worker");
        assert!(look(&mut task, &project, "fine", &digest, false).is_err());
        home.set_more("HARNESS_SESSION", "");
        assert!(look(&mut task, &project, "fine", &digest, false).is_err());
        home.set_more("HARNESS_SESSION", "reviewer");
        assert!(look(&mut task, &project, "read the diff", "stale", false).is_err());
        look(&mut task, &project, "read the diff", &digest, false).unwrap();
        assert_eq!(verdict(&task).as_deref(), Some("pass"));
        write(&root, "scripts/test.sh", "exit 0 # again\n");
        assert_eq!(
            verdict(&task).as_deref(),
            Some("fail"),
            "a later edit is looked at again"
        );

        home.set_more("HARNESS_SESSION", "worker");
        let digest = found(&root, &task).unwrap().unwrap().digest;
        let said = crate::inbox::add(&project, "yes, drop that check", "worker", "prompt")
            .unwrap()
            .unwrap();
        look(&mut task, &project, &said.id, &digest, false).unwrap();
        assert!(task
            .checks_review
            .unwrap()
            .evidence
            .contains("yes, drop that check"));
    }
}
