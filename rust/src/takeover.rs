//! Taking on a system nobody can explain any more: what the repository and the record already say about it.
//!
//! `harness takeover` reads git, the files and this engineer's own records, runs nothing of the project's and
//! keeps nothing. What it cannot find it names, one question each: that list is the work of a takeover. The
//! people it names are a lead to ask, so they come in the order of the alphabet and without a count.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::Value;

use crate::bail;
use crate::fundamentals::{self, DEBT};
use crate::paths::Project;
use crate::shell::quote;
use crate::tasks::{self, Task};
use crate::util::{self, Moment, Result};
use crate::{asks, bootstrap, boundaries, evidence, handoff, memory, scripts};

/// Commits read at most, the latest first.
const COMMITS: usize = 5000;
/// How long git may take for one answer.
const PATIENCE: Duration = Duration::from_secs(15);
/// Tasks whose handoffs are read, the latest first.
const TASKS: usize = 300;
/// How long to compare the open tasks' working trees with the directory.
const LOOK: Duration = Duration::from_secs(5);
/// Files held against the owners' patterns.
const OWNED: usize = 20_000;
/// Lines of one kind; the rest is counted.
const ROWS: usize = 5;

/// What is looked at: a directory or a file of the repository, or all of it.
struct Place {
    project: Project,
    /// The top of the git checkout, or the project's root outside git.
    top: PathBuf,
    /// From the top, with `/`; empty for the whole repository.
    path: String,
    git: bool,
}

/// Text of a file, a commit or a name, fit for one line of a terminal.
fn clean(text: &str, limit: usize) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    util::one_line(
        &text
            .chars()
            .map(|c| if hidden(c) { ' ' } else { c })
            .collect::<String>(),
        limit,
    )
}

fn shown(path: &str) -> String {
    format!("`{}`", clean(path, 120))
}

fn place(asked: &str) -> Result<Place> {
    let project = crate::paths::require_project(None, false)?;
    let here = util::realpath(&std::env::current_dir().unwrap_or_else(|_| project.root.clone()));
    let toplevel = util::git_toplevel(&project.root).map(|top| util::realpath(&top));
    let git = toplevel.is_some();
    let top = toplevel.unwrap_or_else(|| util::realpath(&project.root));
    let mut place = Place {
        project: Project::lenient(project.root),
        top,
        path: String::new(),
        git,
    };
    if asked.is_empty() {
        return Ok(place);
    }
    let wanted = here.join(crate::paths::expand_user(asked));
    if !wanted.exists() {
        bail!("there is no {} here. For something that was deleted: `git log --diff-filter=D --name-only`", clean(asked, 200));
    }
    let wanted = util::realpath(&wanted);
    let directory = if wanted.is_dir() {
        wanted.as_path()
    } else {
        wanted.parent().unwrap_or(&wanted)
    };
    let own = !git
        || util::git_toplevel(directory)
            .map(|top| util::realpath(&top))
            .as_ref()
            == Some(&place.top);
    let Some(inside) = wanted.strip_prefix(&place.top).ok().filter(|_| own) else {
        bail!(
            "{} is not part of the repository {}. Run it there: `harness -C <directory> takeover`",
            clean(asked, 200),
            place.top.display()
        );
    };
    place.path = inside
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    Ok(place)
}

impl Place {
    fn whole(&self) -> bool {
        self.path.is_empty()
    }

    fn holds(&self, file: &str) -> bool {
        self.whole()
            || file
                .strip_prefix(self.path.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }

    /// Whether a text names this place. One word alone (`docs`) is only a name when a `/` follows it.
    fn named_in(&self, text: &str) -> bool {
        let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
        self.whole()
            || text.match_indices(self.path.as_str()).any(|(at, found)| {
                let before = text[..at].chars().next_back();
                let after = text[at + found.len()..].chars().next();
                !before.is_some_and(|c| word(c) || c == '/')
                    && !after.is_some_and(word)
                    && (self.path.contains(['/', '.']) || after == Some('/'))
            })
    }

    fn ask(&self, args: &[&str]) -> Option<String> {
        let mut words = vec!["-c", "log.showSignature=false", "-c", "log.follow=false"];
        words.extend(args);
        let literal = format!(":(literal){}", self.path);
        words.extend(["--", if self.whole() { "." } else { &literal }]);
        let (code, out, _) = util::git_timed(&self.top, &words, PATIENCE, &[]);
        (code == 0).then_some(out)
    }

    fn files(&self) -> Option<Vec<String>> {
        let out = self.ask(&["ls-files", "-z"])?;
        Some(
            out.split('\0')
                .filter(|file| !file.is_empty())
                .map(String::from)
                .collect(),
        )
    }
}

// --- history -----------------------------------------------------------------------------------------------

struct Commit {
    root: bool,
    day: String,
    who: String,
    subject: String,
    files: Vec<String>,
}

/// `log -z --name-only` with every field between NULs. No field or name can hold one, and no file name is empty.
fn commits(out: &str) -> Vec<Commit> {
    let mut parts = out
        .split('\0')
        .map(|part| part.strip_prefix('\n').unwrap_or(part));
    let mut found: Vec<Commit> = Vec::new();
    while let Some(part) = parts.next() {
        if part.is_empty() {
            // An empty part opens a commit when a hash follows it.
            let Some(hash) = parts.next() else { break };
            if !matches!(hash.len(), 40 | 64) || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
                continue;
            }
            let mut field = || parts.next().unwrap_or("").to_string();
            let (parents, day, who, subject) = (field(), field(), field(), field());
            found.push(Commit {
                root: parents.is_empty(),
                day,
                who,
                subject,
                files: Vec::new(),
            });
        } else if let Some(commit) = found.last_mut() {
            commit.files.push(part.to_string());
        }
    }
    found
}

const FORMAT: &str = "--format=%x00%H%x00%P%x00%cs%x00%aN%x00%s";

/// What git tells of the place, and what it does not.
#[derive(Default)]
struct History {
    commits: Vec<Commit>,
    /// The latest commits when the period holds none, for whom to ask and when it last moved.
    before: Vec<Commit>,
    shallow: bool,
    /// More commits than were read.
    cut: bool,
    /// Why there is none, as an answer to "what happened here".
    none: String,
}

fn history(place: &Place, since: Moment) -> History {
    let mut told = History::default();
    if !place.git {
        told.none = "this is no git repository".into();
        return told;
    }
    if util::git_head(&place.top).is_empty() {
        told.none = "the repository has no commit yet".into();
        return told;
    }
    told.shallow = util::git(&place.top, &["rev-parse", "--is-shallow-repository"]).1 == "true";
    let (since, most) = (
        format!("--since={}", util::iso(since)),
        format!("--max-count={}", COMMITS + 1),
    );
    let Some(out) = place.ask(&[
        "log",
        "--no-merges",
        "--no-renames",
        "--name-only",
        "-z",
        &since,
        &most,
        FORMAT,
        "HEAD",
    ]) else {
        told.none = format!(
            "git gave no history within {} s; name a smaller directory or a shorter period",
            PATIENCE.as_secs()
        );
        return told;
    };
    told.commits = commits(&out);
    told.cut = told.commits.len() > COMMITS;
    told.commits.truncate(COMMITS);
    // Where a shallow clone was cut, one commit seems to have made everything.
    let real = |commit: &Commit| !(told.shallow && commit.root);
    told.commits.retain(real);
    if told.commits.is_empty() {
        let out = place
            .ask(&["log", "--no-merges", "-z", "--max-count=20", FORMAT, "HEAD"])
            .unwrap_or_default();
        told.before = commits(&out);
        told.before.retain(real);
        if told.before.is_empty() {
            told.none = if told.shallow {
                "this clone is shallow and holds no commit here; `git fetch --unshallow`"
            } else {
                "no commit touches it"
            }
            .into();
        }
    }
    told
}

/// Named like a test, a module of unit tests included.
fn is_test(file: &str) -> bool {
    crate::loosened::is_test(file)
        || matches!(file.rsplit('/').next(), Some("tests.rs" | "test.rs"))
}

/// Code somebody reads to understand a system: not tests, examples, or what was fetched or generated. A place without
/// code (configuration, templates) is read as what it is.
fn worth_reading(files: &[String]) -> (BTreeSet<&str>, bool) {
    let code = |file: &&String| {
        fundamentals::is_product_code(file)
            && !is_test(file)
            && !fundamentals::is_sample(file)
            && !fundamentals::is_made(file)
    };
    let found: BTreeSet<&str> = files.iter().filter(code).map(String::as_str).collect();
    let is_code = !found.is_empty();
    let rest = || {
        files
            .iter()
            .map(String::as_str)
            .filter(|file| {
                !fundamentals::is_prose(file)
                    && !fundamentals::is_made(file)
                    && !file.ends_with(".lock")
            })
            .collect()
    };
    (if is_code { found } else { rest() }, is_code)
}

/// Commits and repairs of each file, by what git recorded. The first commit adds everything, so it says nothing.
fn moved<'a>(commits: &'a [Commit], known: &BTreeSet<&str>) -> Vec<(&'a str, usize, usize)> {
    let mut found: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for commit in commits.iter().filter(|commit| !commit.root) {
        let repair = fundamentals::says_fix(&commit.subject);
        for file in commit
            .files
            .iter()
            .filter(|file| known.contains(file.as_str()))
        {
            let held = found.entry(file).or_default();
            held.0 += 1;
            held.1 += usize::from(repair);
        }
    }
    let mut found: Vec<_> = found
        .into_iter()
        .map(|(file, (all, repairs))| (file, all, repairs))
        .collect();
    found.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    found
}

/// Files a program usually starts from, by their names alone.
fn starts(files: &[String]) -> Vec<&str> {
    static START: OnceLock<Regex> = OnceLock::new();
    let start = START.get_or_init(|| {
        Regex::new(r"(?i)(?:^|/)(?:(?:__)?main(?:__)?|index|app|application|program|server|cli|manage|wsgi|asgi|lib)\.(?:rs|py|go|[cm]?[jt]sx?|java|kt|rb|php|cs|c|cc|cpp|swift|dart)$|(?:^|/)src/bin/[^/]+\.rs$").expect("entry names")
    });
    let mut found: Vec<&str> = files
        .iter()
        .map(String::as_str)
        .filter(|file| {
            start.is_match(file)
                && !is_test(file)
                && !fundamentals::is_sample(file)
                && !fundamentals::is_made(file)
        })
        .collect();
    let rank = |file: &str| match file.rsplit('/').next().unwrap_or("") {
        name if name.trim_start_matches('_').starts_with("main") => 0,
        name if name.starts_with("index.") || name.starts_with("lib.") => 2,
        _ => 1,
    };
    found.sort_by_key(|file| (rank(file), file.matches('/').count(), *file));
    found
}

// --- the record --------------------------------------------------------------------------------------------

/// The last pass of a command, and its last run when that one failed.
fn last_runs(rows: &[Value], command: &str) -> Option<String> {
    let text = |row: &Value, key: &str| {
        row.get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let command = util::one_line(command, 160);
    let mine: Vec<&Value> = rows
        .iter()
        .filter(|row| text(row, "command") == command)
        .collect();
    let passed = |row: &&&Value| row.get("exit_code").and_then(Value::as_i64) == Some(0);
    let say = |row: &Value| {
        let at = text(row, "at");
        let ago = util::parse_iso(&at)
            .map(|at| format!(", {} ago", util::human_delta(util::now() - at)))
            .unwrap_or_default();
        format!(
            "{}{ago}, at commit {} ({})",
            at.get(..10).unwrap_or(""),
            text(row, "head"),
            text(row, "id")
        )
    };
    let pass = mine
        .iter()
        .rfind(passed)
        .map(|row| format!("last passed {}", say(row)));
    let failed = mine
        .last()
        .filter(|row| !passed(row))
        .map(|row| format!("the last run FAILED {}", say(row)));
    (pass.is_some() || failed.is_some()).then(|| {
        [failed, pass]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("; ")
    })
}

struct Record {
    /// Of this place, the latest first.
    tasks: Vec<Task>,
    /// Open tasks nobody could place, by count.
    unplaced: usize,
    cut: bool,
}

/// The tasks of this repository that touch the place: by the files they closed with, the files they change now, or
/// because their text names it.
fn record(place: &Place, rows: &[Value]) -> Result<Record> {
    let ran: BTreeSet<&str> = rows
        .iter()
        .filter_map(|row| row.get("task")?.as_str())
        .filter(|id| !id.is_empty())
        .collect();
    let id = place.project.id();
    let mut same: HashMap<String, bool> = HashMap::new();
    let mut all = tasks::all_tasks()?;
    all.retain(|task| {
        task.state != "cancelled"
            && (ran.contains(task.id.as_str())
                || tasks::in_checkout(task, &place.project.root)
                || *same.entry(task.root.clone()).or_insert_with(|| {
                    Path::new(&task.root).is_dir() && Project::lenient(&task.root).id() == id
                }))
    });
    all.sort_by(|a, b| b.updated.cmp(&a.updated).then(a.id.cmp(&b.id)));
    let mut told = Record {
        tasks: Vec::new(),
        unplaced: 0,
        cut: all.len() > TASKS,
    };
    let started = Instant::now();
    for task in all.into_iter().take(TASKS) {
        let open = task.closed.is_none();
        let text = || {
            format!(
                "{}\n{}\n{}",
                task.title,
                task.goal,
                std::fs::read_to_string(handoff::path_for(&task)).unwrap_or_default()
            )
        };
        let files = || match &task.result {
            Some(result) => Some(result.files.clone()),
            None if open && started.elapsed() < util::patience(LOOK) => {
                tasks::changed_files(Path::new(&task.root), &task)
                    .ok()
                    .flatten()
            }
            None => None,
        };
        if place.whole()
            || place.named_in(&text())
            || files().is_some_and(|files| files.iter().any(|file| place.holds(file)))
        {
            told.tasks.push(task);
        } else if open {
            told.unplaced += 1;
        }
    }
    Ok(told)
}

fn who_and_when(task: &Task) -> String {
    let day = task
        .closed
        .as_deref()
        .unwrap_or(&task.created)
        .get(..10)
        .unwrap_or("")
        .to_string();
    format!(
        "{} ({}, {} {day})",
        clean(&task.title, 140),
        task.id,
        task.state
    )
}

/// What the tasks of the place say, by kind.
fn on_record(tasks: &[Task]) -> [(&'static str, Vec<String>); 5] {
    let open = |task: &&Task| task.closed.is_none();
    let is_debt = |task: &&Task| task.title.starts_with(DEBT);
    let mut decided = Vec::new();
    let mut causes = Vec::new();
    for task in tasks {
        let answers = asks::load(&task.id).unwrap_or_default();
        decided.extend(answers.iter().filter_map(|ask| {
            Some(format!(
                "{} → {} ({}, {})",
                clean(&ask.what, 120),
                clean(&ask.answer.as_ref()?.what, 120),
                ask.id,
                task.id
            ))
        }));
        decided.extend(
            handoff::section_excerpt(task, "## Decisions")
                .map(|text| format!("{} ({}, its handoff)", clean(&text, 200), task.id)),
        );
        causes.extend(
            handoff::section_excerpt(task, "## Root cause")
                .map(|text| format!("{} ({}, its handoff)", clean(&text, 200), task.id)),
        );
    }
    [
        ("Decided", decided),
        (
            "Open",
            tasks
                .iter()
                .filter(open)
                .filter(|task| !is_debt(task) && !fundamentals::is_incident(task))
                .map(who_and_when)
                .collect(),
        ),
        (
            "Left for later",
            tasks
                .iter()
                .filter(open)
                .filter(is_debt)
                .map(who_and_when)
                .collect(),
        ),
        (
            "Incidents",
            tasks
                .iter()
                .filter(|task| fundamentals::is_incident(task))
                .map(who_and_when)
                .collect(),
        ),
        ("Root causes", causes),
    ]
}

// --- people ------------------------------------------------------------------------------------------------

/// Who can be asked, and whether somebody declared it.
fn people(place: &Place, files: &[String], told: &History) -> (Vec<String>, bool) {
    let few = &files[..files.len().min(OWNED)];
    let cut = |read: usize| {
        if files.len() > read {
            format!(" (from the first {read} files)")
        } else {
            String::new()
        }
    };
    let all = |names: BTreeSet<String>| {
        let more = names.len().saturating_sub(12);
        let names: Vec<String> = names.into_iter().take(12).collect();
        format!(
            "{}{}",
            names.join(", "),
            if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            }
        )
    };
    if let Ok(config) = place.project.config() {
        let areas = config.owners.areas.iter().filter(|area| {
            few.iter()
                .any(|file| area.path.iter().any(|glob| util::glob_match(file, glob)))
        });
        let names: BTreeSet<String> = areas.map(|area| clean(&area.owner, 60)).collect();
        if !names.is_empty() {
            return (
                vec![format!(
                    "Declared owners: {}{} — `[[owners.area]]` in .harness/project.toml",
                    all(names),
                    cut(few.len())
                )],
                true,
            );
        }
    }
    if let Some((source, names, read)) = boundaries::reviewers(&place.top, few) {
        let names: BTreeSet<String> = names.iter().map(|name| clean(name, 60)).collect();
        if !names.is_empty() {
            return (
                vec![format!("Named in {source}: {}{}", all(names), cut(read))],
                true,
            );
        }
    }
    let mut last: BTreeMap<String, &str> = BTreeMap::new();
    for commit in told.commits.iter().chain(&told.before) {
        // Some write their address where the name goes.
        let name = clean(commit.who.split('@').next().unwrap_or(""), 60);
        if !name.is_empty()
            && !name.ends_with("[bot]")
            && (last.len() < ROWS || last.contains_key(&name))
        {
            last.entry(name).or_insert(&commit.day);
        }
    }
    let mut lines: Vec<String> = last
        .iter()
        .map(|(name, day)| format!("{name}, whose last commit here is of {day}"))
        .collect();
    if !lines.is_empty() {
        lines.push("A lead to ask, in the order of the alphabet. A name in a commit can be wrong, a program's, or of somebody who left.".into());
    }
    (lines, false)
}

// --- the page ----------------------------------------------------------------------------------------------

struct Page {
    lines: Vec<String>,
    /// What could not be found: the question, and why it is open.
    open: Vec<(String, String)>,
}

impl Page {
    fn section(&mut self, title: &str, lines: Vec<String>) {
        if !lines.is_empty() {
            self.lines.push(format!("\n## {title}"));
            self.lines.extend(lines.into_iter().map(|line| {
                if line.starts_with(' ') {
                    line
                } else {
                    format!("- {line}")
                }
            }));
        }
    }

    fn ask(&mut self, question: impl Into<String>, why: impl Into<String>) {
        self.open.push((question.into(), why.into()));
    }
}

fn some(mut found: Vec<String>, most: usize, see: &str) -> Vec<String> {
    let more = found.len().saturating_sub(most);
    found.truncate(most);
    if more > 0 {
        found.push(format!(
            "… and {more} more{}",
            if see.is_empty() {
                String::new()
            } else {
                format!(": {see}")
            }
        ));
    }
    found
}

fn how_it_runs(place: &Place, files: &[String], rows: &[Value], page: &mut Page) -> Result<()> {
    let root = &place.project.root;
    let config = place.project.config()?;
    let mut lines = Vec::new();
    let run_of =
        |command: &str| last_runs(rows, command).unwrap_or_else(|| "no run on record".into());
    let stated = tasks::stated_gate(root);
    let (gate, from) = match &stated {
        Some(gate) => (gate.clone(), "declared".to_string()),
        None => bootstrap::detect_gate(root),
    };
    if gate.is_empty() {
        page.ask(
            "Which one command says this is good?",
            "no gate is declared or detected; `harness init --verify <command>` declares it",
        );
    } else {
        lines.push(format!(
            "Gate: `{}` ({}) — {}",
            clean(&gate, 160),
            if stated.is_some() {
                from
            } else {
                "detected, declared by nobody".into()
            },
            run_of(&gate)
        ));
        if stated.is_none() {
            page.ask(
                format!(
                    "Is `{}` the command that says this is good?",
                    clean(&gate, 160)
                ),
                "it was detected from the files, and nobody declared it",
            );
        }
        if !rows.iter().any(|row| {
            row.get("exit_code").and_then(Value::as_i64) == Some(0)
                && row.get("command").and_then(Value::as_str)
                    == Some(util::one_line(&gate, 160).as_str())
        }) {
            page.ask(
                "Does its verification pass today?",
                "no passing run is on this computer's record; run it: `harness verify`",
            );
        }
    }
    let mut checks: Vec<String> = config
        .gates
        .part
        .iter()
        .filter(|part| part.run != gate)
        .map(|part| {
            format!(
                "Part `{}`: `{}` — {}",
                clean(&part.id, 40),
                clean(&part.run, 120),
                run_of(&part.run)
            )
        })
        .collect();
    let here = |when: &[String]| {
        when.is_empty()
            || files
                .iter()
                .take(OWNED)
                .any(|file| when.iter().any(|glob| util::glob_match(file, glob)))
    };
    checks.extend(
        config
            .dod
            .item
            .iter()
            .filter(|item| !item.run.is_empty() && here(&item.when))
            .map(|item| {
                format!(
                    "Check `{}`: `{}` — {}",
                    clean(&item.id, 40),
                    clean(&item.run, 120),
                    run_of(&item.run)
                )
            }),
    );
    lines.extend(some(checks, 8, "`.harness/project.toml`"));
    let commands: Vec<String> = scripts::entry_points(&root.to_string_lossy())
        .iter()
        .map(|command| shown(command))
        .collect();
    if !commands.is_empty() {
        lines.push(format!(
            "Commands at its root: {}",
            some(commands, 12, "").join(" · ")
        ));
    }
    let described = bootstrap::find_environments(root);
    for (kind, name) in [("ci", "CI"), ("services", "Services")] {
        let found: Vec<String> = described
            .iter()
            .filter(|found| found.kind == kind)
            .map(|found| shown(&found.what))
            .collect();
        if !found.is_empty() {
            lines.push(format!("{name}: {}", some(found, 4, "").join(" · ")));
        }
    }
    let tools: Vec<String> = config
        .tools
        .keys()
        .map(|name| format!("`harness x {}`", clean(name, 40)))
        .collect();
    if tools.is_empty() {
        page.ask(
            "Where does it run, and how is it released, watched and rolled back?",
            "the project declares no operation (`[tools.<name>]`)",
        );
    } else {
        lines.push(format!(
            "Operations: {}",
            some(tools, 12, "`harness tools`").join(" · ")
        ));
    }
    page.section("How it is run and verified", lines);
    Ok(())
}

fn where_to_read(
    place: &Place,
    files: &[String],
    told: &History,
    days: i64,
    page: &mut Page,
) -> Vec<String> {
    static ROOT_DOC: OnceLock<Regex> = OnceLock::new();
    let doc = ROOT_DOC.get_or_init(|| Regex::new(r"(?i)^(?:docs?/)?(?:readme|architecture|design|overview|contributing|agents|claude|runbook)(?:\.(?:md|rst|adoc|txt))?$").expect("document names"));
    let within = |file: &str| {
        if place.whole() {
            file.to_string()
        } else {
            file.strip_prefix(&format!("{}/", place.path))
                .unwrap_or("")
                .to_string()
        }
    };
    let mut lines = Vec::new();
    // How often a document names the place; its own documents need not.
    let mut naming: BTreeMap<String, usize> = files
        .iter()
        .filter(|file| doc.is_match(&within(file)))
        .map(|file| (file.clone(), 0))
        .collect();
    if !place.whole() && place.git {
        let told = util::git_timed(
            &place.top,
            &[
                "grep",
                "-z",
                "-c",
                "-I",
                "-F",
                "--no-recurse-submodules",
                "-e",
                &place.path,
                "--",
                "*.md",
                "*.rst",
                "*.adoc",
            ],
            PATIENCE,
            &[],
        )
        .1;
        for (file, times) in told.lines().filter_map(|line| line.split_once('\0')) {
            if !file
                .rsplit('/')
                .next()
                .is_some_and(|name| name.to_lowercase().starts_with("changelog"))
            {
                naming.insert(file.into(), times.parse().unwrap_or(0));
            }
        }
    }
    // Its own first, then those that name it most; a translation says nothing new.
    static TRANSLATED: OnceLock<Regex> = OnceLock::new();
    let translated = TRANSLATED
        .get_or_init(|| Regex::new(r"\.[a-z]{2}(?:-[A-Z]{2})?(\.\w+)$").expect("translations"));
    let mut documents: Vec<String> = naming
        .keys()
        .filter(|file| {
            !translated.is_match(file)
                || !naming.contains_key(translated.replace(file, "$1").as_ref())
        })
        .cloned()
        .collect();
    documents.sort_by_key(|file| (!place.holds(file), std::cmp::Reverse(naming[file])));
    if documents.is_empty() {
        page.ask(
            "What is it for, and what does it promise to whom?",
            "no README or design document was found for it",
        );
    } else {
        lines.push(format!(
            "Documents: {}",
            some(documents.iter().map(|file| shown(file)).collect(), 6, "").join(" · ")
        ));
    }
    let first = starts(files);
    if first.is_empty() {
        page.ask(
            "Where does a request or a run enter it?",
            "no file here has the name of an entry point",
        );
    } else {
        lines.push(format!(
            "Entry points, by their names: {}",
            some(first.iter().map(|file| shown(file)).collect(), 6, "").join(" · ")
        ));
    }
    let (known, is_code) = worth_reading(files);
    let counted = moved(&told.commits, &known);
    let of = |(file, all, repairs): &(&str, usize, usize)| {
        format!(
            "  - {} — {all} commit(s), {repairs} named a fix",
            shown(file)
        )
    };
    let what = if is_code {
        "code without tests"
    } else {
        "files other than documents"
    };
    let mut nested = Vec::new();
    if !counted.is_empty() {
        nested.push(format!(
            "Changed most in {days} days ({what}, {} commit(s) read):",
            told.commits.len()
        ));
        nested.extend(counted.iter().take(ROWS).map(of));
        let mut repaired: Vec<_> = counted
            .iter()
            .filter(|found| found.2 > 0)
            .copied()
            .collect();
        repaired.sort_by(|a, b| b.2.cmp(&a.2).then(b.1.cmp(&a.1)).then(a.0.cmp(b.0)));
        if !repaired.is_empty() {
            nested.push("Repaired most, by the words of the commits:".to_string());
            nested.extend(repaired.iter().take(ROWS).map(of));
        }
    }
    if counted.is_empty() && !told.commits.is_empty() {
        nested.push(format!(
            "{} commit(s) in {days} days, none of them a later change to its {what}.",
            told.commits.len()
        ));
    }
    let complete = !told.shallow && !told.cut && told.none.is_empty();
    if complete && !known.is_empty() {
        let touched: BTreeSet<&str> = told
            .commits
            .iter()
            .flat_map(|commit| &commit.files)
            .map(String::as_str)
            .collect();
        let still = known.iter().filter(|file| !touched.contains(*file)).count();
        if still > 0 {
            nested.push(format!("{still} of {} such files had no commit in that time. Old is not the same as unused.", known.len()));
        }
    }
    lines.extend(nested);
    if let Some(last) = told.before.first() {
        lines.push(format!(
            "No commit here in {days} days; the last one is of {}. For more: `--days <n>`.",
            last.day
        ));
    }
    page.section("Where to start reading", lines);
    if !told.none.is_empty() {
        page.ask("How did it come to be what it is?", told.none.clone());
    } else if told.shallow {
        page.ask(
            "What happened before this clone begins?",
            "it is shallow, so older commits are missing; `git fetch --unshallow`",
        );
    } else if told.cut {
        page.ask(
            "What do the older commits say?",
            format!(
                "only the latest {COMMITS} were read; name a smaller directory or a shorter period"
            ),
        );
    }
    if !files.iter().any(|file| is_test(file)) {
        page.ask(
            "What proves a change to it?",
            if place.whole() {
                "no file is named like a test"
            } else {
                "no file under this path is named like a test; its tests may live elsewhere"
            },
        );
    }
    documents
}

/// A document that records a decision, by where it is kept or how it is named.
pub(crate) fn is_decision_record(path: &str) -> bool {
    static ADR: OnceLock<Regex> = OnceLock::new();
    ADR.get_or_init(|| Regex::new(r"(?i)(?:^|/)(?:adrs?|decisions?|decision[-_]records?)/[^/]+\.(?:md|rst|adoc)$|(?:^|/)adr[-_]?\d[^/]*\.(?:md|rst|adoc)$").expect("decision records"))
        .is_match(path)
}

/// Everything already known about a system or a directory, and what is not.
pub fn draw(asked: &str, days: i64) -> Result<String> {
    if !(1..=36_500).contains(&days) {
        bail!("--days is between 1 and 36500");
    }
    let place = place(asked)?;
    let since = util::now() - chrono::TimeDelta::days(days);
    // Git reads no date before its own epoch.
    let since = since.max(util::parse_iso("1970-01-02T00:00:00Z")?);
    let rows = evidence::index_rows(&place.project.id());
    let mut page = Page {
        lines: Vec::new(),
        open: Vec::new(),
    };
    let name = if place.whole() {
        clean(&place.project.id(), 80)
    } else {
        format!(
            "{} in {}",
            shown(&place.path),
            clean(&place.project.id(), 80)
        )
    };
    page.lines.push(format!("# Taking on {name}\n\nRead on {} from git, the files and your own record on this computer. Nothing was run.", util::iso(util::now()).get(..10).unwrap_or("")));

    let listed = if place.git {
        place.files()
    } else {
        Some(Vec::new())
    };
    if listed.is_none() {
        page.ask(
            "Which files are part of it?",
            format!(
                "git did not list them within {} s; name a smaller directory",
                PATIENCE.as_secs()
            ),
        );
    } else if listed.as_ref().is_some_and(Vec::is_empty) {
        page.ask("Which files are part of it?", "git tracks nothing here");
    }
    let files = listed.unwrap_or_default();
    let told = history(&place, since);
    how_it_runs(&place, &files, &rows, &mut page)?;
    let documents = where_to_read(&place, &files, &told, days, &mut page);

    let record = record(&place, &rows)?;
    let mut kinds = on_record(&record.tasks);
    // The latest one written has the highest number.
    let written: Vec<String> = files
        .iter()
        .chain(&documents)
        .filter(|file| is_decision_record(file))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .rev()
        .map(|file| shown(file))
        .collect();
    kinds[0].1.splice(0..0, written);
    if kinds[0].1.is_empty() {
        page.ask(
            "Why is it built this way, and what was rejected?",
            "no decision about it is on record",
        );
    }
    if kinds[3].1.is_empty() && kinds[4].1.is_empty() {
        page.ask(
            "What broke here before, and why?",
            "no incident or root cause about it is on record",
        );
    }
    let id = place.project.id();
    let about = |text: &str, project: &str| project == id && place.named_in(text);
    let mut known: Vec<String> = memory::memories(Some(&id), "")
        .iter()
        .filter(|held| about(&held.text, &held.project))
        .map(|held| {
            format!(
                "{} (memory `{}`)",
                clean(&held.text, 160),
                clean(&held.name, 60)
            )
        })
        .collect();
    known.extend(
        memory::lessons(Some(&id), true)
            .iter()
            .filter(|held| about(&held.text, &held.project))
            .map(|held| format!("{} ({})", clean(&held.text, 160), held.id)),
    );
    let mut lines = Vec::new();
    for (kind, found) in kinds.into_iter().chain([("Learned", known)]) {
        lines.extend(
            some(found, ROWS, "")
                .into_iter()
                .map(|line| format!("{kind}: {line}")),
        );
    }
    if record.unplaced > 0 {
        lines.push(format!(
            "{} more open task(s) of this repository do not name this path: `harness board`",
            record.unplaced
        ));
    }
    if record.cut {
        lines.push(format!("Only the latest {TASKS} tasks were read."));
    }
    page.section("On record", lines);

    let (names, declared) = people(&place, &files, &told);
    if !declared {
        page.ask(
            "Who answers for it?",
            if names.is_empty() {
                "no owner is declared, and no commit names anybody"
            } else {
                "no owner is declared; the names above are only from commits"
            },
        );
    }
    page.section("Who can be asked", names);
    if !place.project.problem().is_empty() {
        let problem = clean(&place.project.problem(), 200);
        page.ask(
            "What does the project declare?",
            format!("its configuration cannot be read: {problem}"),
        );
    }
    page.ask(
        "Who relies on it from outside this repository?",
        "harness reads only this repository; ask, and look at who calls it in production",
    );

    let open = std::mem::take(&mut page.open);
    page.section(
        "What could not be found",
        open.iter()
            .map(|(question, why)| format!("{question} — {why}"))
            .collect(),
    );
    let title = if place.whole() {
        "Take over this system".to_string()
    } else {
        format!("Take over {}", clean(&place.path, 100))
    };
    let items: String = open
        .iter()
        .map(|(question, _)| format!(" \\\n    --dod {}", quote(&format!("Answered: {question}"))))
        .collect();
    page.section(
        "Keep what you find out",
        vec![
            format!(
                "As a task, if you want one:\n  harness task new {}{items}",
                quote(&title)
            ),
            "A fact: `harness memory add \"<fact, and the path it is about>\"`".into(),
            "A decision you had to reconstruct: `harness template adr`, committed beside the code"
                .into(),
            "A way of working: `harness playbook add <name> --file <page.md>`".into(),
            "How to take a system on: `harness playbook takeover`".into(),
        ],
    );
    Ok(page.lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(path: &str) -> Place {
        Place {
            project: Project::new("/nowhere"),
            top: PathBuf::from("/nowhere"),
            path: path.into(),
            git: true,
        }
    }

    #[test]
    fn a_log_is_read_by_its_fields_whatever_a_subject_or_a_file_is_called() {
        let hash = "a".repeat(40);
        let out = format!("\0{hash}\0{hash}\x002027-01-02\0Ada\0fix: \x1b[31m\nrefund\0\nsrc/a.rs\0src/\x1e b.rs\0\0{hash}\0\x002027-01-01\0\0\0\nsrc/a.rs\0");
        let found = commits(&out);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].root, found[0].who.as_str()), (false, "Ada"));
        assert_eq!(found[0].files, ["src/a.rs", "src/\x1e b.rs"]);
        assert!(found[1].root && found[1].who.is_empty() && found[1].files == ["src/a.rs"]);
        assert!(commits("").is_empty());
        assert_eq!(
            moved(&found, &BTreeSet::from(["src/a.rs"])),
            [("src/a.rs", 1, 1)],
            "the first commit is not a change"
        );
    }

    #[test]
    fn a_text_names_a_path_and_not_a_word_that_begins_like_it() {
        assert!(at("src/pay").named_in("the retry in `src/pay` is fixed"));
        assert!(at("src/pay").named_in("see src/pay/refund.rs"));
        assert!(!at("src/pay").named_in("see src/payroll and old/src/pay"));
        assert!(!at("docs").named_in("write the docs"));
        assert!(at("docs").named_in("write docs/a.md"));
        assert!(
            at("src/pay").holds("src/pay/a.rs")
                && !at("src/pay").holds("src/payroll/a.rs")
                && at("").holds("x")
        );
    }

    #[test]
    fn what_is_shown_is_one_line_without_control_characters() {
        assert_eq!(clean("a\x1b[2J\r\nb\u{202e}c", 80), "a [2J b c");
    }

    #[test]
    fn main_files_come_first_and_samples_never() {
        let files = [
            "web/index.ts",
            "svc/api/main.go",
            "tests/main.rs",
            "examples/app.py",
            "vendor/x/main.go",
            "cli.py",
            "src/domain.rs",
        ]
        .map(String::from);
        assert_eq!(
            starts(&files),
            ["svc/api/main.go", "cli.py", "web/index.ts"]
        );
    }
}
