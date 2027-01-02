//! The facts somebody needs before they read another one's change, on one page: `harness review`.
//!
//! Read from git and the record. Nothing of the change is run or checked out, and nothing is judged: no
//! verdict, no score, no word about who wrote it. What the author says stands apart, as a claim, and so does
//! what harness could not see. The questions at the end come from the facts above them; where no fact asks
//! one, there is none. Signing stays where it was: [`crate::fundamentals::review`].
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::config::OwnersConfig;
use crate::fundamentals::{self, Weight};
use crate::own_change::{self, Piece};
use crate::paths::Project;
use crate::tasks::{self, Task};
use crate::util::{self, Result};
use crate::{bail, loosened};

/// Lines of one section, and files whose text is read to count tests in.
const SHOWN: usize = 8;
const FILES_SHOWN: usize = 20;
const READ: usize = 300;
/// A file larger than this is not read to count tests in, in bytes.
const LARGE: u64 = 2_000_000;
/// How far back a file's history is counted, in days before the change began, and in commits.
pub(crate) const DAYS: i64 = 90;
const HISTORY: &str = "--max-count=3000";

/// git, reading only: no program of the repository's configuration, nothing fetched.
fn git(root: &Path, args: &[&str]) -> Option<String> {
    let words: Vec<&str> = [
        "-c",
        "log.showSignature=false",
        "-c",
        "core.fsmonitor=false",
    ]
    .iter()
    .chain(args)
    .copied()
    .collect();
    let (code, out, _) = util::git_query_with_env(
        root,
        &words,
        util::GIT_TIMEOUT,
        &[("GIT_NO_LAZY_FETCH".to_string(), "1".to_string())],
    );
    (code == 0).then_some(out)
}

/// Text somebody else wrote, on one line. What a terminal would act on, or hide, becomes a visible mark.
fn plain(text: &str, limit: usize) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    util::one_line(
        &text
            .chars()
            .map(|c| if hidden(c) { '\u{fffd}' } else { c })
            .collect::<String>(),
        limit,
    )
}

fn count(number: usize, one: &str) -> String {
    format!("{number} {one}{}", if number == 1 { "" } else { "s" })
}

fn listed(paths: &[String], limit: usize) -> String {
    let more = paths.len().saturating_sub(limit);
    let shown: Vec<String> = paths
        .iter()
        .take(limit)
        .map(|path| plain(path, 120))
        .collect();
    format!(
        "{}{}",
        shown.join(", "),
        if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        }
    )
}

// --- which change ------------------------------------------------------------------------------------------

/// One side of a comparison: the commit, and the name it goes by here.
struct Side {
    commit: String,
    name: String,
}

/// The commit a name stands for: here, or on `origin` as last fetched.
fn side(root: &Path, name: &str) -> Result<Side> {
    let odd = name.starts_with('-')
        || name.chars().count() > 250
        || name.chars().any(|c| c.is_control() || c.is_whitespace());
    let known = |reference: &str| {
        let held = git(
            root,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{reference}^{{commit}}"),
            ],
        )?;
        (held.len() >= 40 && held.chars().all(|c| c.is_ascii_hexdigit())).then_some(held)
    };
    if !odd {
        for reference in [name.to_string(), format!("refs/remotes/origin/{name}")] {
            if let Some(commit) = known(&reference) {
                return Ok(Side {
                    commit,
                    name: reference.trim_start_matches("refs/remotes/").to_string(),
                });
            }
        }
    }
    bail!(
        "`{}` is no commit, branch or tag here. A colleague's branch has to be fetched first (`git fetch`); a task goes with -t",
        plain(name, 80)
    )
}

/// Both sides of what was asked for: `base..tip`, or one name held against the project's main branch.
fn sides(root: &Path, asked: &str, configured: &str) -> Result<(Side, Side)> {
    let named = |name: &str| side(root, if name.is_empty() { "HEAD" } else { name });
    if let Some((base, tip)) = asked.split_once("...").or_else(|| asked.split_once("..")) {
        return Ok((named(base)?, named(tip)?));
    }
    let tip = named(asked)?;
    let Some(base) = util::git_default_branches(root, configured)
        .iter()
        .find_map(|name| side(root, name).ok())
    else {
        bail!("harness finds no main branch here to compare with: name both sides, `harness review <base>..<branch>`");
    };
    Ok((base, tip))
}

// --- what changed ------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq)]
struct File {
    path: String,
    /// Where it was, for one that moved.
    from: String,
    /// Added, Deleted, Modified, Renamed, Type; '?' when git does not hold it yet.
    status: char,
    /// Lines added and removed; None when git shows none.
    lines: Option<(u64, u64)>,
    /// Another repository, by its commit.
    linked: bool,
}

/// The files between a commit and another, or the working tree without one. All of them, or those at `paths`.
fn files(root: &Path, base: &str, tip: Option<&str>, paths: &[String]) -> Option<Vec<File>> {
    let mut words = vec![
        "diff",
        "--raw",
        "--numstat",
        "-z",
        "-M",
        "--no-ext-diff",
        "--no-textconv",
        "--ignore-submodules=dirty",
        base,
    ];
    words.extend(tip);
    words.push("--");
    words.extend(paths.iter().map(String::as_str));
    git(root, &words).map(|text| parsed(&text))
}

/// `--raw --numstat -z`: every file once as `:modes ids status`, then once as `added removed`.
fn parsed(text: &str) -> Vec<File> {
    let mut found: Vec<File> = Vec::new();
    let mut words = text.split('\0');
    let mut counted = BTreeMap::new();
    while let Some(word) = words.next() {
        if let Some(raw) = word.strip_prefix(':') {
            let status = raw
                .rsplit(' ')
                .next()
                .and_then(|status| status.chars().next())
                .unwrap_or('M');
            let first = words.next().unwrap_or("").to_string();
            let (from, path) = if matches!(status, 'R' | 'C') {
                (first, words.next().unwrap_or("").to_string())
            } else {
                (String::new(), first)
            };
            let linked = raw.split(' ').take(2).any(|mode| mode == "160000");
            found.push(File {
                path,
                from,
                status,
                lines: None,
                linked,
            });
        } else if let Some((added, (removed, path))) = word
            .split_once('\t')
            .and_then(|(added, rest)| Some((added, rest.split_once('\t')?)))
        {
            let path = if path.is_empty() {
                words.nth(1).unwrap_or("")
            } else {
                path
            };
            counted.insert(
                path.to_string(),
                added.parse().ok().zip(removed.parse().ok()),
            );
        }
    }
    for file in &mut found {
        file.lines = counted.get(&file.path).copied().flatten();
    }
    found
}

/// Add the files of another piece of the same work: one that both changed is one file, with the lines of both.
fn join(held: &mut Vec<File>, more: Vec<File>) {
    for file in more {
        match held.iter_mut().find(|known| known.path == file.path) {
            Some(known) => {
                known.lines = known
                    .lines
                    .zip(file.lines)
                    .map(|(one, other)| (one.0 + other.0, one.1 + other.1));
            }
            None => held.push(file),
        }
    }
}

fn short(commit: &str) -> String {
    commit.chars().take(12).collect()
}

/// Every path the change touches: a file that moved touches both places.
fn touched(files: &[File]) -> Vec<String> {
    let both: BTreeSet<&String> = files
        .iter()
        .flat_map(|file| [&file.from, &file.path])
        .filter(|path| !path.is_empty())
        .collect();
    both.into_iter().cloned().collect()
}

/// What a build server runs on every change, by where such servers look for it.
fn is_pipeline(path: &str) -> bool {
    path.starts_with(".github/workflows/")
        || path.starts_with(".circleci/")
        || matches!(
            path,
            ".gitlab-ci.yml" | "Jenkinsfile" | "azure-pipelines.yml" | ".travis.yml"
        )
}

// --- what is known of these files --------------------------------------------------------------------------

/// Repaired often enough, among its other changes, to ask why.
pub(crate) fn mended(commits: usize, fixes: usize) -> bool {
    fixes >= 3 && fixes * 4 >= commits
}

/// Files changed or repaired again and again in the time before `base`: path, commits, commits that say they fix.
fn worn(root: &Path, base: &str, files: &[File]) -> Vec<(String, usize, usize)> {
    fn original(file: &File) -> &str {
        if file.from.is_empty() {
            &file.path
        } else {
            &file.from
        }
    }
    // Only product paths enter the history map below. A rename can still
    // refer to one, even when the new name is a document or a test.
    if !files
        .iter()
        .any(|file| fundamentals::is_product_code(original(file)))
    {
        return Vec::new();
    }
    let Some(began) =
        git(root, &["show", "-s", "--format=%ct", base]).and_then(|text| text.parse::<i64>().ok())
    else {
        return Vec::new();
    };
    let since = format!("--since=@{}", began - DAYS * 86_400);
    let _timer = crate::review_timing::stage("history");
    let Some(hot) = hot_paths(root, base, &since) else {
        return Vec::new();
    };
    let mut out: Vec<(String, usize, usize)> = files
        .iter()
        .filter_map(|file| {
            let (commits, fixes) = *hot.get(&util::digest(original(file), 64))?;
            Some((file.path.clone(), commits, fixes))
        })
        .collect();
    out.sort_by_key(|(_, commits, fixes)| std::cmp::Reverse((*fixes, *commits)));
    out
}

type Hot = BTreeMap<String, (usize, usize)>;

// Only the advisory history of repeatedly changed files is kept between pages.
// Re-read the exact ordered commits, trees, parents and subjects: a shallow
// checkout can gain history without changing HEAD. Never cache the current diff,
// task data or a verdict. Bound disk use to sixteen slots, even across clones.
fn hot_paths(root: &Path, base: &str, since: &str) -> Option<Hot> {
    let run = |paths| {
        let mut args = vec![
            "log",
            "-z",
            "--no-merges",
            "--no-renames",
            HISTORY,
            since,
            "--format=%x01%H %T %P%x02%s",
        ];
        if paths {
            args.push("--name-only");
        }
        args.extend([base, "--"]);
        git(root, &args)
    };
    let slot = util::digest(&root.to_string_lossy(), 1);
    let path = crate::machine::machine_home().join(format!("review-history/{slot}.json"));
    let previous = std::fs::metadata(&path)
        .ok()
        .filter(|m| m.is_file() && m.len() <= 512 * 1024)
        .and_then(|_| util::read_json(&path).ok().flatten());
    let key = |log: &str| {
        let headers = log
            .split('\0')
            .filter(|word| word.starts_with('\x01'))
            .collect::<Vec<_>>();
        util::digest(
            &format!("v1:{}\0{}", env!("CARGO_PKG_VERSION"), headers.join("\0")),
            64,
        )
    };
    if let Some(previous) = previous {
        if let Some(index) = run(false) {
            let id = key(&index);
            if let Some(hit) = history_hit(&previous, &id) {
                crate::review_timing::count("history_hits", 1);
                return Some(hit);
            }
        }
    }
    let log = run(true)?;
    let mut seen = BTreeMap::<&str, (usize, usize)>::new();
    let mut fix = false;
    for word in log.split('\0').map(|word| word.trim_start_matches('\n')) {
        if let Some(header) = word.strip_prefix('\x01') {
            fix = fundamentals::says_fix(header.split_once('\x02')?.1);
        } else if fundamentals::is_product_code(word) {
            let one = seen.entry(word).or_default();
            one.0 += 1;
            one.1 += usize::from(fix);
        }
    }
    let mut every: Vec<usize> = seen.values().map(|(commits, _)| *commits).collect();
    every.sort_unstable();
    let usual = every.get(every.len() / 2).copied().unwrap_or(0);
    let hot: Hot = seen
        .into_iter()
        .filter_map(|(file, (commits, fixes))| {
            (mended(commits, fixes) || (commits >= 10 && commits >= 3 * usual))
                .then(|| (util::digest(file, 64), (commits, fixes)))
        })
        .collect();
    if hot.len() <= 4096 {
        let row = history_record(&key(&log), &hot);
        let _ = util::atomic_replace(&path, &row.to_string(), 0o600);
    }
    Some(hot)
}

fn history_record(key: &str, hot: &Hot) -> serde_json::Value {
    let sum = util::digest(&serde_json::json!([key, hot]).to_string(), 64);
    serde_json::json!({"key": key, "hot":hot, "sum":sum})
}

fn history_hit(record: &serde_json::Value, key: &str) -> Option<Hot> {
    if record["key"] != key {
        return None;
    }
    let hot: Hot = serde_json::from_value(record["hot"].clone()).ok()?;
    (*record == history_record(key, &hot)).then_some(hot)
}

/// The subjects of the commits, newest first.
fn subjects(root: &Path, range: &str) -> Option<Vec<String>> {
    let log = git(
        root,
        &["log", "-z", "--no-merges", "--format=%s", range, "--"],
    )?;
    let said = log
        .split('\0')
        .map(|subject| subject.trim_start_matches('\n'))
        .filter(|subject| !subject.is_empty());
    Some(said.map(|subject| plain(subject, 120)).collect())
}

/// Only the range page displays a merge count.
fn range_summary(root: &Path, base: &str, tip: &str) -> Option<(Vec<String>, usize)> {
    let range = format!("{base}..{tip}");
    let said = subjects(root, &range)?;
    let merges = git(root, &["rev-list", "--count", "--merges", &range, "--"])?
        .parse()
        .unwrap_or(0);
    Some((said, merges))
}

// --- the page ----------------------------------------------------------------------------------------------

/// What the page is made of, whichever way the change came in.
#[derive(Default)]
struct Page {
    files: Vec<File>,
    weighty: Vec<(Weight, String, String)>,
    /// Product code that changed while no test did.
    untested: Vec<String>,
    loosened: Vec<String>,
    worn: Vec<(String, usize, usize)>,
    /// Where the areas are declared, and each owner with the files that changed in its area.
    owners: (String, BTreeMap<String, Vec<String>>),
    said: Vec<String>,
    recorded: Vec<String>,
    open: Vec<String>,
    unseen: Vec<String>,
}

impl Page {
    /// Everything the paths alone tell.
    fn from_paths(
        files: Vec<File>,
        root: &Path,
        core: &[String],
        owners: &OwnersConfig,
        tests_changed: bool,
    ) -> Self {
        let paths = touched(&files);
        let weighty: Vec<(Weight, String, String)> = paths
            .iter()
            .filter_map(|path| {
                fundamentals::weight(path, core).map(|(weight, why)| (weight, path.clone(), why))
            })
            .collect();
        let product = |file: &&File| {
            fundamentals::is_product_code(&file.path) && !fundamentals::is_made(&file.path)
        };
        // A file that only moved, or went away, has nothing a new test would show; data has its own question.
        let data: BTreeSet<&String> = weighty
            .iter()
            .filter(|(weight, ..)| *weight == Weight::Data)
            .map(|(_, path, _)| path)
            .collect();
        let alters = |file: &&File| {
            file.status != 'D'
                && !data.contains(&file.path)
                && !(file.status == 'R' && file.lines == Some((0, 0)))
        };
        let untested = if tests_changed {
            Vec::new()
        } else {
            files
                .iter()
                .filter(product)
                .filter(alters)
                .map(|file| file.path.clone())
                .collect()
        };
        let mut areas: (String, BTreeMap<String, Vec<String>>) = Default::default();
        if let Some((source, known)) = crate::boundaries::areas(root, owners) {
            areas.0 = source;
            for path in &paths {
                for owner in tasks::owners_of(&known, path) {
                    areas
                        .1
                        .entry(plain(owner, 60))
                        .or_default()
                        .push(path.clone());
                }
            }
        }
        let mut unseen = Vec::new();
        let shut: Vec<String> = files
            .iter()
            .filter(|file| file.lines.is_none() && !file.linked && file.status != '?')
            .map(|file| file.path.clone())
            .collect();
        if !shut.is_empty() {
            unseen.push(format!(
                "the lines of {}: binary, or marked so",
                listed(&shut, 5)
            ));
        }
        let linked: Vec<String> = files
            .iter()
            .filter(|file| file.linked)
            .map(|file| file.path.clone())
            .collect();
        if !linked.is_empty() {
            unseen.push(format!(
                "what changed inside {}: another repository, here only by its commit",
                listed(&linked, 5)
            ));
        }
        Page {
            files,
            weighty,
            untested,
            owners: areas,
            unseen,
            ..Page::default()
        }
    }

    fn questions(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (kind, ask) in [
            (Weight::Data, "while old and new code run side by side, which of them reads the new structure, and what can no longer be put back?"),
            (Weight::Contract, "who still sends or reads the old form, and what do they get?"),
            (Weight::Infrastructure, "how does whoever applies it notice that it went wrong, and what is the step back?"),
            (Weight::Sensitive, "what happens when the same request comes twice, or from somebody who may not?"),
            (Weight::Core, "the project named it core. What behaves differently in it now, and what happens when that part fails?"),
        ] {
            let of: Vec<String> = self.weighty.iter().filter(|(weight, ..)| *weight == kind).map(|(_, path, _)| path.clone()).collect();
            if !of.is_empty() {
                out.push(format!("{}: {ask}", listed(&of, 2)));
            }
        }
        if !self.untested.is_empty() {
            out.push(format!(
                "{}: which test fails when this is wrong? None changed with it.",
                listed(&self.untested, 2)
            ));
        }
        if let [first, rest @ ..] = &self.loosened[..] {
            let more = if rest.is_empty() {
                String::new()
            } else {
                format!(" (and {} more above)", rest.len())
            };
            out.push(format!(
                "{}{more}: what catches now what this caught before?",
                plain(first, 160)
            ));
        }
        if let Some((path, _, fixes)) = self
            .worn
            .iter()
            .find(|(_, commits, fixes)| mended(*commits, *fixes))
        {
            out.push(format!("{} was repaired {fixes} times lately: does this take the cause away, or mend the same place again?", plain(path, 120)));
        }
        if self.owners.1.len() > 1 {
            let names: Vec<String> = self.owners.1.keys().cloned().collect();
            out.push(format!(
                "{}: has each of them seen what changes for it?",
                listed(&names, 5)
            ));
        }
        out
    }

    fn render(&self, head: &str, tail: &str) -> String {
        let mut out = format!("{head}\nFacts from git and the record. Nothing of the change was run, and nothing here is a verdict.\n");
        let mut section = |title: &str, lines: Vec<String>, limit: usize| {
            if !lines.is_empty() {
                out.push_str(&format!("\n{title}\n"));
                lines
                    .iter()
                    .take(limit)
                    .for_each(|line| out.push_str(&format!("- {line}\n")));
                if lines.len() > limit {
                    out.push_str(&format!("- and {} more\n", lines.len() - limit));
                }
            }
        };
        let (added, removed) = self
            .files
            .iter()
            .filter_map(|file| file.lines)
            .fold((0, 0), |sum, one| (sum.0 + one.0, sum.1 + one.1));
        let mut files: Vec<&File> = self.files.iter().collect();
        // What ships first, then what tests it, then the rest; the larger change first.
        files.sort_by_key(|file| {
            let rank = match (
                fundamentals::is_made(&file.path),
                loosened::is_test(&file.path),
            ) {
                (false, false) if fundamentals::is_product_code(&file.path) => 0,
                (false, true) => 1,
                _ => 2,
            };
            (
                rank,
                std::cmp::Reverse(file.lines.map_or(0, |(added, removed)| added + removed)),
            )
        });
        let shown = files.into_iter().map(|file| {
            let lines = file
                .lines
                .map_or("no lines shown".to_string(), |(added, removed)| {
                    format!("+{added} -{removed}")
                });
            let how = match file.status {
                'A' | '?' => ", new".to_string(),
                'D' => ", deleted".to_string(),
                'R' => format!(", was {}", plain(&file.from, 120)),
                'C' => format!(", copied from {}", plain(&file.from, 120)),
                'T' => ", another kind of file now".to_string(),
                _ => String::new(),
            };
            let made = if fundamentals::is_made(&file.path) {
                ", generated or fetched"
            } else {
                ""
            };
            format!("{} ({lines}{how}{made})", plain(&file.path, 160))
        });
        section(
            &format!(
                "What changed: {}, +{added} -{removed}",
                count(self.files.len(), "file")
            ),
            shown.collect(),
            FILES_SHOWN,
        );
        section(
            "Costs more than a revert when it is wrong",
            self.weighty
                .iter()
                .map(|(_, _, why)| plain(why, 200))
                .collect(),
            SHOWN,
        );
        let mut checks: Vec<String> = Vec::new();
        if !self.untested.is_empty() {
            checks.push(format!(
                "code changed and no test did: {}",
                listed(&self.untested, 5)
            ));
        }
        let pipelines: Vec<String> = touched(&self.files)
            .into_iter()
            .filter(|path| is_pipeline(path))
            .collect();
        if !pipelines.is_empty() {
            checks.push(format!(
                "what the pipeline runs changed: {}",
                listed(&pipelines, 5)
            ));
        }
        checks.extend(self.loosened.iter().map(|line| plain(line, 200)));
        section("Tests and checks", checks, SHOWN);
        section(
            &format!("Changed often in the {DAYS} days before"),
            self.worn
                .iter()
                .map(|(path, commits, fixes)| {
                    format!(
                        "{}: {}, {fixes} of them say they fix something",
                        plain(path, 160),
                        count(*commits, "commit")
                    )
                })
                .collect(),
            5,
        );
        let owners = self
            .owners
            .1
            .iter()
            .map(|(owner, paths)| format!("{owner}: {}", listed(paths, 3)));
        section(
            &format!("Whose files, by {}", self.owners.0),
            owners.collect(),
            SHOWN,
        );
        section(
            "What the author says (claims, to be checked)",
            self.said.clone(),
            12,
        );
        section(
            "Runs harness recorded for this task",
            self.recorded.clone(),
            SHOWN,
        );
        section("Still open on the task", self.open.clone(), 2 * SHOWN);
        let mut unseen = self.unseen.clone();
        unseen.push("whether it does what it says; a check that asks for less than before; callers outside this repository; what was said elsewhere".to_string());
        section("Not seen", unseen, 12);
        section("Questions these facts raise", self.questions(), 10);
        format!("{}\n\n{tail}", out.trim_end())
    }
}

// --- a branch or a range -----------------------------------------------------------------------------------

/// The text of the files tests are counted in, on both sides.
type Texts = BTreeMap<String, [Option<String>; 2]>;

/// These texts, and whether every one could be read.
fn texts(
    root: &Path,
    base: &str,
    tip: &str,
    files: &[File],
    unseen: &mut Vec<String>,
) -> (Texts, bool) {
    let mut held = Texts::new();
    let mut shut = Vec::new();
    for path in touched(files)
        .into_iter()
        .filter(|path| loosened::may_test(path))
    {
        if held.len() + shut.len() >= READ {
            unseen.push(format!("tests lost or skipped: more than {READ} files may hold tests, too many to count in"));
            return (Texts::new(), false);
        }
        let of = files.iter().find(|file| file.path == path);
        // A path that is only where a file moved from was there before and is not now.
        let there = of.map_or([true, false], |file| {
            [!matches!(file.status, 'A' | 'R' | 'C'), file.status != 'D']
        });
        let read = |commit: &str| {
            let name = format!("{commit}:{path}");
            let size = git(root, &["cat-file", "-s", &name])?.parse::<u64>().ok()?;
            if size > LARGE {
                None
            } else {
                git(root, &["cat-file", "blob", &name])
            }
        };
        let both = [there[0].then(|| read(base)), there[1].then(|| read(tip))];
        if both.iter().any(|side| matches!(side, Some(None))) {
            shut.push(path);
        } else {
            held.insert(path, both.map(Option::flatten));
        }
    }
    if !shut.is_empty() {
        unseen.push(format!(
            "tests in {}: too large, an odd name, or not in this clone",
            listed(&shut, 5)
        ));
    }
    (held, shut.is_empty())
}

/// `harness review <branch>`, `harness review <base>..<tip>`.
pub fn of_range(cwd: &Path, asked: &str) -> Result<String> {
    let Some(root) = util::git_toplevel(cwd) else {
        bail!("not inside a repository: cd into one first")
    };
    let project = Project::lenient(&root);
    let config = project.config()?;
    let (against, tip) = sides(&root, asked, &config.project.base)?;
    let Some(base) = git(&root, &["merge-base", &against.commit, &tip.commit])
        .map(|text| text.lines().next().unwrap_or("").to_string())
    else {
        bail!(
            "{} and {} share no history here (a shallow clone hides it: `git fetch --unshallow`)",
            plain(&against.name, 80),
            plain(&tip.name, 80)
        );
    };
    let (from, name) = (plain(&against.name, 80), plain(&tip.name, 80));
    if base == tip.commit {
        return Ok(format!("{name} holds nothing that {from} does not have. For what was merged already, name both ends: `harness review <base>..<tip>`"));
    }
    let Some(files) = files(&root, &base, Some(&tip.commit), &[]) else {
        bail!(
            "git could not compare {} with {}: it failed, or took more than a minute",
            short(&base),
            short(&tip.commit)
        );
    };
    let mut unseen = vec!["what was pushed since the last `git fetch`".to_string()];
    let (texts, all) = texts(&root, &base, &tip.commit, &files, &mut unseen);
    // Rust keeps tests beside the code: with some of it unread, "no test changed" is not known.
    let tests_changed = !all
        || files
            .iter()
            .any(|file| loosened::is_test(&file.path) && file.status != 'D')
        || texts.iter().any(|(path, [before, now])| {
            loosened::test_edited(
                path,
                before.as_deref().unwrap_or(""),
                now.as_deref().unwrap_or(""),
            )
        });
    let mut page = Page::from_paths(
        files,
        &root,
        &config.core.path,
        &config.owners,
        tests_changed,
    );
    page.unseen.append(&mut unseen);

    let gate = tasks::gate_for(&root).unwrap_or_default();
    if gate.is_empty() {
        page.unseen.push(
            "changes to what verifies this repository: harness knows no verification command here"
                .to_string(),
        );
    }
    let held = |at: usize| {
        let (texts, root) = (&texts, &root);
        let commit = [&base, &tip.commit][at].clone();
        move |path: &str| {
            texts.get(path).map_or_else(
                || git(root, &["show", &format!("{commit}:{path}")]),
                |both| both[at].clone(),
            )
        }
    };
    let counted: Vec<String> = texts.keys().cloned().collect();
    page.loosened = loosened::between(&root, &counted, &held(0), &held(1), &gate)?;
    page.worn = worn(&root, &base, &page.files);
    let (said, merges) = range_summary(&root, &base, &tip.commit).unwrap_or_default();
    let commits = count(said.len(), "commit");
    page.said = said;

    if git(&root, &["rev-parse", "--is-shallow-repository"]).as_deref() == Some("true") {
        page.unseen
            .push("history before this shallow clone begins".to_string());
    }
    let remote = format!("refs/remotes/origin/{}", tip.name);
    if git(&root, &["rev-parse", "--verify", "--quiet", &remote])
        .is_some_and(|commit| commit != tip.commit)
    {
        page.unseen.push(format!(
            "origin/{name}, as last fetched, is at another commit than {name} here"
        ));
    }
    if tip.commit == util::git_head(&root)
        && util::git_status(&root).is_some_and(|entries| !entries.is_empty())
    {
        page.unseen
            .push("what is not committed here: only commits are compared".to_string());
    }
    let merged = if merges > 0 {
        format!(", {}", count(merges, "merge"))
    } else {
        String::new()
    };
    let head = format!(
        "{name} ({}) against {from}, from where they parted ({}): {commits}{merged}",
        short(&tip.commit),
        short(&base)
    );
    let mut tail = format!(
        "Read it: `git diff {} {}`. How to read it and write a finding: `harness playbook review`",
        short(&base),
        short(&tip.commit)
    );
    match task_on(&root, &tip) {
        Some(task) => {
            // A range page never discloses local command arguments. A matching task is a
            // lead, not proof that a check ran against the commit under review.
            page.recorded = runs(&task, Some(&tip.commit));
            tail.push_str(&format!("\nA task here works on it, {}: `harness review -t {}` has its record and how to sign", task.id, task.id));
        }
        None => tail.push_str("\nharness knows no open task for this branch here, so there is nothing to sign. Write each finding where the change is discussed; harness posts nothing."),
    }
    Ok(page.render(&head, &tail))
}

/// The open task that began on this branch of this repository, or the one in hand where it is checked out.
fn task_on(root: &Path, tip: &Side) -> Option<Task> {
    let in_hand = || {
        tasks::focused().filter(|task| {
            tip.commit == util::git_head(root)
                && util::realpath(Path::new(&task.root)) == util::realpath(root)
        })
    };
    let branch = tip.name.as_str();
    let place = crate::paths::place(root);
    let here = |task: &Task| {
        task.baselines
            .iter()
            .any(|known| known.place == place && known.branch == branch)
    };
    let main = matches!(branch, "main" | "master" | "HEAD");
    tasks::all_tasks()
        .ok()?
        .into_iter()
        .find(|task| {
            !main
                && !matches!(task.state.as_str(), "done" | "cancelled" | "integrated")
                && here(task)
        })
        .or_else(in_hand)
}

// --- a task ------------------------------------------------------------------------------------------------

/// Show each command once per project. Keep earlier failures visible even
/// when the latest run passed, without claiming that a failure is unresolved.
fn runs(task: &Task, tip: Option<&str>) -> Vec<String> {
    let mut lines = Vec::new();
    for project in crate::claims::projects(task) {
        let rows = crate::evidence::entries(&project, 0, &task.id);
        let (_, commands) = crate::delivery_review::history::for_project(&project, rows.iter());
        for command in commands {
            let row = command.latest;
            let id = row["id"].as_str().unwrap_or("");
            let status = match row["exit_code"].as_i64() {
                Some(0) => "passed",
                Some(_) => "FAILED",
                None => "unknown",
            };
            let mut line = format!("{} {}", plain(id, 80), status);
            if let Some(tip) = tip {
                let head = row["head"].as_str().unwrap_or("");
                line.push_str(if head.len() < 12 {
                    " (task run, revision unknown)"
                } else if tip.starts_with(head) {
                    " (task run at this commit, workspace may differ)"
                } else {
                    " (task run on another revision)"
                });
            } else {
                let cmd = row["command"].as_str().unwrap_or("");
                line.push_str(&format!(": `{}`", plain(cmd, 100)));
            }
            if let Some(last) = command.previous_failure {
                line.push_str(&format!(
                    " ({} earlier failed, latest failure {})",
                    command.prior_failures,
                    plain(last, 80)
                ));
            }
            // Place unsuccessful checks and retries ahead of clean checks on a bounded page.
            let rank = match row["exit_code"].as_i64() {
                Some(0) if command.prior_failures == 0 => 2,
                Some(0) => 1,
                _ => 0,
            };
            lines.push((rank, line));
        }
    }
    if !lines.is_empty() {
        crate::telemetry::delivery_review();
    }
    lines.sort_by_key(|(rank, _)| *rank);
    lines.into_iter().map(|(_, line)| line).collect()
}

/// `harness review -t <task>`: the same page for a task here, its work not yet committed included, and how to sign.
pub fn of_task(task: &Task) -> Result<String> {
    if matches!(task.state.as_str(), "done" | "cancelled" | "integrated") {
        bail!(
            "{} is {}: read its commits instead, `harness review <base>..<tip>`",
            task.id,
            task.state
        );
    }
    let root = PathBuf::from(&task.root);
    if !root.is_dir() {
        bail!(
            "the checkout of {} is not on this machine: {}",
            task.id,
            root.display()
        );
    }
    let project = Project::lenient(&root);
    let config = project.config()?;
    let _reading = util::Reading::begin();
    let _roots = tasks::review_roots(&root)?;
    if let Some(reason) = own_change::empty_review(task) {
        return Ok(reason);
    }
    let (results, facts) = {
        let _timer = crate::review_timing::stage("evaluation");
        tasks::evaluate_review(&root, task)?
    };
    let diff_timer = crate::review_timing::stage("diff_history");
    let changed = facts.changed;
    let tests_changed = facts.tests_changed;
    let mut root_pieces = Vec::new();
    let (mut found, mut hot, mut said, mut unseen) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    if changed.is_none() {
        unseen.push("which files changed: git could not tell where the change began".to_string());
    }
    for within in facts.repositories {
        let repo = root.join(&within);
        let mut held = Vec::new();
        let pieces: Vec<Piece> =
            own_change::pieces_for_scope(&repo, task, facts.scopes.get(&within))
                .into_iter()
                .filter(|piece| !piece.from.is_empty())
                .collect();
        if within.is_empty() {
            root_pieces = pieces.clone();
        }
        for piece in &pieces {
            let Piece { from, to, .. } = piece;
            let clean = to
                .is_none()
                .then(|| crate::task_snapshot::clean_review_head(&repo))
                .flatten();
            let Some(more) = files(
                &repo,
                from,
                to.as_deref().or(clean.as_deref()),
                &piece.paths(),
            ) else {
                unseen.push("Git could not read the full diff".into());
                continue;
            };
            join(&mut held, more);
            let range = format!("{from}..{}", to.as_deref().unwrap_or("HEAD"));
            let commits = subjects(&repo, &range).unwrap_or_default();
            said.extend(
                commits
                    .into_iter()
                    .map(|subject| format!("commit: {subject}")),
            );
        }
        if held.is_empty() {
            continue;
        }
        hot.extend(worn(&repo, &pieces[0].from, &held));
        if !within.is_empty() {
            for path in held
                .iter_mut()
                .flat_map(|file| [&mut file.path, &mut file.from])
                .filter(|path| !path.is_empty())
            {
                *path = format!("{within}/{path}");
            }
        }
        found.extend(held);
    }
    drop(diff_timer);
    let _timer = crate::review_timing::stage("render");
    // What the review is signed for: files git does not hold yet are among them.
    let known: BTreeSet<String> = touched(&found).into_iter().collect();
    let new = changed
        .unwrap_or_default()
        .into_iter()
        .filter(|path| !known.contains(path));
    found.extend(new.map(|path| File {
        path,
        status: '?',
        ..File::default()
    }));
    if found.is_empty() {
        if !unseen.is_empty() {
            bail!("incomplete review: {}", unseen.join(", "));
        }
        return Ok(format!(
            "{} has changed no file yet: there is nothing to review.",
            task.id
        ));
    }

    let mut page = Page::from_paths(
        found,
        &root,
        &config.core.path,
        &config.owners,
        tests_changed,
    );
    page.unseen.append(&mut unseen);
    page.loosened = facts.loosened;
    page.worn = hot;
    if let Some(scope) = crate::handoff::section_excerpt(task, crate::requirements::SCOPE) {
        page.said.push(format!("scope: {}", plain(&scope, 400)));
    }
    page.said.extend(said);
    page.recorded = runs(task, None);
    let open = tasks::gaps(&results);
    page.open = open
        .iter()
        .filter(|item| item.id != "reviewed")
        .map(|item| format!("{}: {}", item.id, plain(&item.text, 160)))
        .collect();

    let layer = tasks::layer_code(&task.layer);
    let head = format!(
        "{}{}: {}",
        task.id,
        if layer.is_empty() {
            String::new()
        } else {
            format!(" ({layer})")
        },
        plain(&task.title, 160)
    );
    let session = tasks::task_session();
    let diffs = root_pieces.into_iter().map(|Piece { from, to, only }| {
        let to = to.map(|to| format!(" {}", short(&to))).unwrap_or_default();
        let only: String = only
            .iter()
            .map(|path| format!(" {}", plain(&crate::shell::quote(path), 400)))
            .collect();
        let only = if only.is_empty() {
            only
        } else {
            format!(" --{only}")
        };
        format!(
            "`git -C {} diff {}{to}{only}`",
            crate::shell::quote(&task.root),
            short(&from)
        )
    });
    let diffs = diffs.collect::<Vec<_>>().join(", ");
    let mut tail = if diffs.is_empty() {
        String::new()
    } else {
        format!("Read it: {diffs}, and the new files. ")
    };
    tail.push_str("How to read it and write a finding: `harness playbook review`\n\nSigning: ");
    tail.push_str(&match results.iter().find(|item| item.id == "reviewed") {
        Some(item) if item.status == "fail" => item.detail.clone(),
        Some(item) => format!("nothing to sign, {}", if item.detail.is_empty() { &item.status } else { &item.detail }),
        None => format!("this change does not ask for somebody else's review. A finding still becomes an item: `harness dod add \"<finding>\" -t {}`", task.id),
    });
    if !session.is_empty() && session.eq_ignore_ascii_case(&task.session) {
        tail.push_str("\nThis session did the work, so it cannot sign.");
    }
    Ok(page.render(&head, &tail))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_or_damaged_history_never_supplies_a_hint() {
        let hot = Hot::from([(util::digest("src/private.rs", 64), (6, 4))]);
        let mut record = history_record("first", &hot);
        assert!(!record.to_string().contains("private"));
        assert_eq!(history_hit(&record, "first"), Some(hot));
        assert!(history_hit(&record, "new history").is_none());
        record["hot"] = serde_json::json!({});
        assert!(history_hit(&record, "first").is_none());
    }

    #[test]
    fn a_name_somebody_chose_stays_on_its_line_and_acts_on_nothing() {
        assert_eq!(
            plain("a\nSigning: done\u{1b}[2J", 80),
            "a\u{fffd}Signing: done\u{fffd}[2J"
        );
        assert_eq!(plain("x\u{202e}gnp.exe", 80), "x\u{fffd}gnp.exe");
        assert_eq!(plain(&"\u{9000}".repeat(300), 40).chars().count(), 40);
    }

    #[test]
    fn renames_binaries_links_and_odd_names_are_read_from_gits_own_form() {
        let text = ":100644 100644 a1 b1 M\0a\tb\nc.rs\0:100644 100644 a2 b2 R090\0old name.rs\0new.rs\0:000000 100644 00 b3 A\0i.png\0:160000 160000 a4 b4 M\0lib\0\
                    3\t1\ta\tb\nc.rs\x002\t0\t\0old name.rs\0new.rs\0-\t-\ti.png\x001\t1\tlib\0";
        let found = parsed(text);
        assert_eq!(
            found
                .iter()
                .map(|file| file.path.as_str())
                .collect::<Vec<_>>(),
            ["a\tb\nc.rs", "new.rs", "i.png", "lib"]
        );
        assert_eq!(found[0].lines, Some((3, 1)));
        assert_eq!(
            (found[1].from.as_str(), found[1].lines, found[1].status),
            ("old name.rs", Some((2, 0)), 'R')
        );
        assert_eq!((found[2].lines, found[2].status), (None, 'A'));
        assert!(found[3].linked && !found[0].linked);
        assert_eq!(
            touched(&found),
            ["a\tb\nc.rs", "i.png", "lib", "new.rs", "old name.rs"]
        );
        assert!(parsed("").is_empty());
    }

    #[test]
    fn a_question_is_asked_only_by_a_fact() {
        let one = |path: &str, status| File {
            path: path.into(),
            status,
            lines: Some((1, 0)),
            ..File::default()
        };
        let page = |files: Vec<File>, tests| {
            Page::from_paths(
                files,
                Path::new("/nowhere"),
                &["pay/**".to_string()],
                &OwnersConfig::default(),
                tests,
            )
        };
        assert!(
            page(vec![one("README.md", 'M'), one("tests/a.py", 'M')], true)
                .questions()
                .is_empty()
        );
        assert!(
            page(vec![one("src/a.py", 'D')], false)
                .questions()
                .is_empty(),
            "a file that went away needs no test"
        );
        assert!(
            page(vec![one("src/a.pb.go", 'M')], false)
                .questions()
                .is_empty(),
            "nobody wrote it"
        );
        assert!(page(vec![one("src/a.py", 'M')], false).questions()[0]
            .starts_with("src/a.py: which test fails"));
        let asked = page(
            vec![
                one("db/migrate/1.sql", 'A'),
                one("api/a.proto", 'M'),
                one("pay/a.py", 'M'),
            ],
            true,
        )
        .questions();
        assert_eq!(asked.len(), 3, "{asked:?}");
        assert!(!page(vec![one("src/a.py", 'M')], true)
            .render("h", "t")
            .contains("Questions"));
    }

    #[test]
    fn repairs_count_only_when_they_are_a_good_part_of_the_changes() {
        assert!(mended(4, 3) && mended(12, 3));
        assert!(!mended(2, 2) && !mended(52, 3));
    }
}
