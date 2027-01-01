//! What harness already knows that bears on a fork: a few facts on the page of `harness judge`, each with its source.
//!
//! Read from the record and from git, and nothing is guessed: where there is no fact there is no line. A fact that
//! cannot be read, or not in time, is left out, because the question stands without it.
use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{answers, calls};
use crate::asks;
use crate::bets::{self, alike};
use crate::config::{ProjectConfig, TEST_LEVELS};
use crate::fundamentals::{self, Weight};
use crate::paths::{self, Project};
use crate::tasks::{self, layer_code, Task};
use crate::util::{self, one_line};

/// Facts at one fork. More would be a report.
const MOST: usize = 3;
/// What git may take for one page, all its questions together.
const PATIENCE: Duration = Duration::from_millis(500);
/// Files whose history is read.
const FILES: usize = 20;
/// How far back a habit goes, and on how many tasks it shows itself.
const LATELY: chrono::TimeDelta = chrono::TimeDelta::days(180);
const HABIT: usize = 2;
/// Work called off sooner than this was opened by mistake, more often than it was thought over.
const LIVED: chrono::TimeDelta = chrono::TimeDelta::hours(1);

/// The page's sources, each read once and only when a fork asks for it.
pub struct Known<'a> {
    task: Option<&'a Task>,
    /// The layer the page is seen from.
    height: &'a str,
    project: Project,
    git_until: OnceCell<Instant>,
    files: OnceCell<Vec<String>>,
    others: OnceCell<Vec<Task>>,
    config: OnceCell<ProjectConfig>,
}

fn day(at: &str) -> &str {
    at.get(..10).unwrap_or(at)
}

fn quoted(text: &str, limit: usize) -> String {
    format!("\u{201c}{}\u{201d}", one_line(text, limit))
}

fn more(many: usize) -> String {
    if many > 1 {
        format!(" and {} more", many - 1)
    } else {
        String::new()
    }
}

fn since(from: &str, to: &str) -> Option<chrono::TimeDelta> {
    Some(util::parse_iso(to).ok()? - util::parse_iso(from).ok()?)
}

/// Closed work with a title like this one.
struct Earlier<'a> {
    task: &'a Task,
    /// Why it did not hold: called off, or repaired since.
    failed: Option<String>,
}

impl<'a> Known<'a> {
    pub fn new(task: Option<&'a Task>, height: &'a str) -> Self {
        let root = task.map_or_else(tasks::cwd_root, |task| PathBuf::from(&task.root));
        Self {
            task,
            height,
            project: Project::lenient(&root),
            git_until: OnceCell::new(),
            files: OnceCell::new(),
            others: OnceCell::new(),
            config: OnceCell::new(),
        }
    }

    /// At most three facts for a fork, the one that weighs most first.
    pub fn at(&self, fork: &str) -> Vec<String> {
        let found = match fork {
            "worth" => self.worth(),
            "budget" => self.budget(),
            "who" => self.who(),
            "option" => self.option(),
            "test" => self.test(),
            "turn" => self.turn(),
            _ => Vec::new(),
        };
        found.into_iter().flatten().take(MOST).collect()
    }

    // --- sources -------------------------------------------------------------------------------------------

    // Reading assignments and open questions can itself take longer than the
    // Git allowance. Start one deadline at the first query and share it across forks.
    fn git_time_left(&self, now: Instant) -> Duration {
        self.git_until
            .get_or_init(|| now + util::patience(PATIENCE))
            .saturating_duration_since(now)
    }

    fn git(&self, root: &Path, args: &[&str]) -> Option<String> {
        let left = self.git_time_left(Instant::now());
        if left.is_zero() {
            return None;
        }
        let words: Vec<&str> = [
            "-c",
            "log.showSignature=false",
            "-c",
            "core.fsmonitor=false",
            "--literal-pathspecs",
        ]
        .iter()
        .chain(args)
        .copied()
        .collect();
        let quiet = [("GIT_NO_LAZY_FETCH", "1"), ("GIT_OPTIONAL_LOCKS", "0")]
            .map(|(key, value)| (key.to_string(), value.to_string()));
        let (code, out, _) = util::git_timed(root, &words, left, &quiet);
        (code == 0).then_some(out)
    }

    /// The files this work touches: those changed since it began, else those its own words name.
    fn files(&self) -> &[String] {
        self.files.get_or_init(|| {
            let Some(task) = self.task else {
                return Vec::new();
            };
            let root = Path::new(&task.root);
            let mut found = BTreeSet::new();
            for begun in task.baselines.iter().filter(|begun| !begun.head.is_empty()) {
                let repo = root.join(&begun.path);
                let changed = self.git(
                    &repo,
                    &[
                        "diff",
                        "--name-only",
                        "--no-renames",
                        "--no-ext-diff",
                        "-z",
                        &begun.head,
                        "--",
                    ],
                );
                let new = self.git(&repo, &["ls-files", "--others", "--exclude-standard", "-z"]);
                for file in changed
                    .iter()
                    .chain(&new)
                    .flat_map(|list| list.split('\0'))
                    .filter(|file| !file.is_empty())
                {
                    found.insert(if begun.path.is_empty() {
                        file.to_string()
                    } else {
                        format!("{}/{file}", begun.path)
                    });
                }
            }
            if found.is_empty() {
                let words = format!("{} {}", task.title, task.goal);
                let inside = |word: &&str| {
                    word.contains(['/', '.'])
                        && Path::new(word)
                            .components()
                            .all(|part| matches!(part, Component::Normal(_)))
                };
                let names = words
                    .split(|c: char| c.is_whitespace() || "`'\"()，。：".contains(c))
                    .map(|word| word.trim_end_matches(['.', ',', ':', ';']))
                    .filter(inside);
                found.extend(
                    names
                        .filter(|name| root.join(name).is_file())
                        .map(String::from),
                );
            }
            found.into_iter().collect()
        })
    }

    fn others(&self) -> &[Task] {
        self.others.get_or_init(|| {
            let mut every = tasks::all_tasks().unwrap_or_default();
            every.retain(|other| self.task.is_none_or(|task| other.id != task.id));
            every
        })
    }

    fn config(&self) -> &ProjectConfig {
        self.config
            .get_or_init(|| self.project.config().cloned().unwrap_or_default())
    }

    /// Other work with a title like this one, the closest first and the latest of equals.
    fn like(&self) -> Vec<&Task> {
        let Some(task) = self.task else {
            return Vec::new();
        };
        let mut found: Vec<(usize, &Task)> = self
            .others()
            .iter()
            .map(|other| (alike(&task.title, &other.title), other))
            .filter(|(words, _)| *words > 0)
            .collect();
        found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.created.cmp(&a.1.created)));
        found.into_iter().map(|(_, other)| other).collect()
    }

    /// Closed work like this one in the same repository, what failed first.
    fn earlier(&self) -> Vec<Earlier<'_>> {
        let here = paths::place(&self.project.root);
        let mut found: Vec<Earlier> = self
            .like()
            .into_iter()
            .filter(|other| match other.state.as_str() {
                "done" => true,
                "cancelled" => since(&other.created, other.closed.as_deref().unwrap_or(""))
                    .is_some_and(|lived| lived >= LIVED),
                _ => false,
            })
            .filter(|other| paths::place(Path::new(&other.root)) == here)
            .map(|task| Earlier {
                task,
                failed: self.failed(task),
            })
            .collect();
        found.sort_by_key(|one| one.failed.is_none());
        found
    }

    /// Why closed work did not hold, if the record says so.
    fn failed(&self, task: &Task) -> Option<String> {
        let closed = task.closed.as_deref()?;
        if task.state == "cancelled" {
            let why = task
                .history
                .iter()
                .rev()
                .find_map(|entry| entry.what.split_once(" -> cancelled"))
                .map_or("", |(_, why)| why.trim_start_matches(':').trim());
            return Some(format!(
                "was called off on {}{}",
                day(closed),
                if why.is_empty() {
                    String::new()
                } else {
                    format!(": {}", one_line(why, 100))
                }
            ));
        }
        let files: BTreeSet<&String> = task
            .result
            .iter()
            .flat_map(|result| &result.files)
            .filter(|file| fundamentals::is_product_code(file))
            .collect();
        let belongs = |other: &&Task| {
            other.related.contains(&task.id)
                || task.related.contains(&other.id)
                || other
                    .result
                    .iter()
                    .flat_map(|result| &result.files)
                    .any(|file| files.contains(file))
        };
        self.others()
            .iter()
            .filter(|other| {
                other.root == task.root
                    && other.state != "cancelled"
                    && (fundamentals::is_fix(other) || fundamentals::is_incident(other))
            })
            .filter(|other| {
                since(closed, &other.created).is_some_and(|after| {
                    after >= chrono::TimeDelta::zero() && after.num_days() <= crate::review::DAYS
                })
            })
            .find(belongs)
            .map(|repair| {
                format!(
                    "was done on {} and repaired since: {} ({})",
                    day(closed),
                    quoted(&repair.title, 80),
                    repair.id
                )
            })
    }

    // --- facts ---------------------------------------------------------------------------------------------

    fn worth(&self) -> Vec<Option<String>> {
        let asked = self.task.and_then(|task| {
            let said = crate::inbox::for_task_in(&paths::home(), &task.id)
                .into_iter()
                .find(|message| message.kind == "task")?;
            let whose = if said.source == "manual" {
                "an agent's summary of what was asked"
            } else {
                "it was asked for in these words"
            };
            Some(format!(
                "{whose}: {} [{}, {}]",
                quoted(&said.text, 160),
                said.id,
                day(&said.at)
            ))
        });
        let earlier = self.earlier().into_iter().next().map(|one| {
            let how = one.failed.unwrap_or_else(|| {
                let summary = if one.task.summary.is_empty() {
                    String::new()
                } else {
                    format!(": {}", one_line(&one.task.summary, 100))
                };
                format!(
                    "was done on {}{summary}",
                    day(one.task.closed.as_deref().unwrap_or(""))
                )
            });
            format!(
                "work like it, {}, {how} [{}]",
                quoted(&one.task.title, 80),
                one.task.id
            )
        });
        vec![
            asked,
            earlier,
            self.task.and_then(|task| bets::reminder(&task.title, "")),
        ]
    }

    fn budget(&self) -> Vec<Option<String>> {
        let due = self
            .task
            .filter(|task| task.deadline.is_some())
            .and_then(|task| {
                let line = crate::clock::line(Some(crate::brief::times_of(task)), None).ok()?;
                Some(format!("{line} [the date of {}]", task.id))
            });
        let took: Vec<(String, &str)> = self
            .earlier()
            .iter()
            .filter(|one| one.task.state == "done")
            .filter_map(|one| {
                Some((
                    util::human_delta(since(
                        one.task.started.as_deref().unwrap_or(&one.task.created),
                        one.task.closed.as_deref()?,
                    )?),
                    one.task.id.as_str(),
                ))
            })
            .take(3)
            .collect();
        let took = (!took.is_empty()).then(|| {
            let (times, ids): (Vec<&str>, Vec<&str>) =
                took.iter().map(|(time, id)| (time.as_str(), *id)).unzip();
            format!(
                "work like it took {} from start to close, nights included [{}]",
                times.join(", "),
                ids.join(", ")
            )
        });
        let dates = crate::estimate::reading().map(|read| format!("{read} [`harness estimate`]"));
        vec![due, took, dates]
    }

    fn who(&self) -> Vec<Option<String>> {
        let owns = crate::position::owns();
        let above = (!owns.is_empty() && tasks::layer_above(self.height, &owns)).then(|| {
            format!(
                "you own up to {}, and this is seen from {} [`harness engineer as`]",
                layer_code(&owns),
                layer_code(self.height)
            )
        });
        let areas = || {
            let (source, owners) =
                crate::boundaries::areas(&self.project.root, &self.config().owners)?;
            let mut held: std::collections::BTreeMap<&str, Vec<&String>> =
                std::collections::BTreeMap::new();
            for file in self.files() {
                for owner in tasks::owners_of(&owners, file) {
                    held.entry(owner).or_default().push(file);
                }
            }
            let named: Vec<String> = held
                .iter()
                .take(3)
                .map(|(owner, files)| {
                    format!(
                        "{} ({}{})",
                        one_line(owner, 60),
                        one_line(files[0], 100),
                        more(files.len())
                    )
                })
                .collect();
            let left = if held.len() > 3 {
                format!(" and {} more", held.len() - 3)
            } else {
                String::new()
            };
            (!named.is_empty()).then(|| {
                format!(
                    "it touches what belongs to {}{left} [{source}]",
                    named.join(", ")
                )
            })
        };
        let waits = self.task.and_then(|task| {
            let open = asks::open(&task.id).ok()?;
            let first = open.first()?;
            Some(format!(
                "{} has not answered {}{} [{}]",
                one_line(&first.who, 60),
                quoted(&first.what, 100),
                more(open.len()),
                first.id
            ))
        });
        let human = self.task.and_then(|task| {
            let open = crate::auth::unanswered_for(Some(&self.project)).ok()?;
            let text = |request: &Value, key: &str| {
                request
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            };
            let mine: Vec<&Value> = open
                .iter()
                .filter(|request| ["", task.id.as_str()].contains(&text(request, "task").as_str()))
                .collect();
            let first = mine.first()?;
            Some(format!(
                "only the human can allow {}{} [{}]",
                quoted(&text(first, "what"), 100),
                more(mine.len()),
                text(first, "id")
            ))
        });
        vec![
            areas(),
            above,
            waits,
            human,
            self.weighty(|weight| weight == Weight::Contract),
        ]
    }

    fn option(&self) -> Vec<Option<String>> {
        let Some(task) = self.task else {
            return Vec::new();
        };
        let bet = bets::of_task(&task.id)
            .pop()
            .map(|bet| format!("already bet on: {}", bet.outcome()));
        let files: BTreeSet<&String> = self
            .files()
            .iter()
            .filter(|file| fundamentals::is_product_code(file))
            .collect();
        let near = |other: &&Task| {
            other
                .result
                .iter()
                .flat_map(|result| &result.files)
                .any(|file| files.contains(file))
                || alike(&task.title, &other.title) > 0
        };
        let decided = self
            .others()
            .iter()
            .rev()
            .filter(|other| other.root == task.root)
            .filter(near)
            .find_map(|other| {
                let ask = asks::load(&other.id)
                    .ok()?
                    .into_iter()
                    .rfind(|ask| !ask.default.is_empty() && ask.answer.is_some())?;
                let answer = ask.answer?;
                Some(format!(
                    "{} decided on work near it: {} → {} [{}, {}]",
                    one_line(&ask.who, 60),
                    quoted(&ask.what, 100),
                    one_line(&answer.what, 100),
                    ask.id,
                    other.id
                ))
            });
        let written = || {
            let listed = self.git(&self.project.root, &["ls-files", "-z"])?;
            let about = format!("{} {}", task.title, task.goal);
            let records = listed
                .split('\0')
                .filter(|file| crate::takeover::is_decision_record(file));
            let (_, file) = records
                .map(|file| (alike(&about, file.rsplit('/').next().unwrap_or(file)), file))
                .filter(|(words, _)| *words > 0)
                .max()?;
            Some(format!(
                "a decision on something like it is written down [{}]",
                one_line(file, 120)
            ))
        };
        vec![bet, decided, written()]
    }

    fn test(&self) -> Vec<Option<String>> {
        let worn = || {
            let code: Vec<&str> = self
                .files()
                .iter()
                .map(String::as_str)
                .filter(|file| fundamentals::is_product_code(file))
                .take(FILES)
                .collect();
            if code.is_empty() {
                return None;
            }
            let from = format!(
                "--since=@{}",
                util::now().timestamp() - crate::review::DAYS * 86_400
            );
            let mut args = vec![
                "log",
                "-z",
                "--no-merges",
                "--no-renames",
                &from,
                "--format=%x01%s",
                "--name-only",
                "HEAD",
                "--",
            ];
            args.extend(&code);
            let log = self.git(&self.project.root, &args)?;
            let mut seen: std::collections::BTreeMap<&str, (usize, usize)> =
                std::collections::BTreeMap::new();
            let mut fix = false;
            for word in log
                .split('\0')
                .map(|word| word.trim_start_matches('\n'))
                .filter(|word| !word.is_empty())
            {
                if let Some(subject) = word.strip_prefix('\u{1}') {
                    fix = fundamentals::says_fix(subject);
                } else {
                    let one = seen.entry(word).or_default();
                    *one = (one.0 + 1, one.1 + usize::from(fix));
                }
            }
            let (file, (commits, fixes)) = seen
                .into_iter()
                .filter(|(_, (commits, fixes))| crate::review::mended(*commits, *fixes))
                .max_by_key(|(_, (_, fixes))| *fixes)?;
            Some(format!("{} of the {commits} commits to {} in the last {} days say they repair something [git]", fixes, one_line(file, 100), crate::review::DAYS))
        };
        let declared: BTreeSet<&str> = self
            .config()
            .dod
            .item
            .iter()
            .map(|item| item.level.as_str())
            .collect();
        let (there, missing): (Vec<&str>, Vec<&str>) = TEST_LEVELS
            .iter()
            .partition(|level| declared.contains(**level));
        let levels = (!there.is_empty() && !missing.is_empty() && self.task.is_some()).then(|| {
            format!(
                "this project declares checks at {}, and none at {} [.harness/project.toml]",
                there.join(", "),
                missing.join(", ")
            )
        });
        vec![self.weighty(|_| true), worn(), levels]
    }

    /// The first touched file a mistake in which costs more than a revert.
    fn weighty(&self, wanted: impl Fn(Weight) -> bool) -> Option<String> {
        let core = &self.config().core.path;
        let found: Vec<String> = self
            .files()
            .iter()
            .filter_map(|file| fundamentals::weight(file, core))
            .filter(|(weight, _)| wanted(*weight))
            .map(|(_, why)| why)
            .collect();
        Some(format!(
            "{}{} [the files it touches]",
            one_line(found.first()?, 160),
            more(found.len())
        ))
    }

    fn turn(&self) -> Vec<Option<String>> {
        let Some(task) = self.task else {
            return Vec::new();
        };
        let now = util::now();
        let taken = calls::of(&task.id);
        let budget = calls::standing(&taken, "budget").map(|call| {
            let begun = task.started.as_deref().unwrap_or(&task.created);
            let used = since(begun, &util::iso(now))
                .map(|used| format!("{} since it began; ", util::human_delta(used)))
                .unwrap_or_default();
            let stop = match call.stops() {
                Some(at) if at <= now => format!(
                    "; the point to think again was {} ago",
                    util::human_delta(now - at)
                ),
                Some(at) => format!(
                    "; the point to think again is in {}",
                    util::human_delta(at - now)
                ),
                None => String::new(),
            };
            format!(
                "{used}the budget was {}, because {}{stop} [taken {}]",
                quoted(&call.what, 100),
                one_line(&call.why, 160),
                day(&call.at)
            )
        });
        let budget = budget.or_else(|| {
            let line = crate::clock::line(Some(crate::brief::times_of(task)), None).ok()?;
            task.deadline
                .as_ref()
                .map(|_| format!("{line} [the date of {}]", task.id))
        });
        let mut runs: Vec<Value> = crate::claims::projects(task)
            .iter()
            .flat_map(|project| crate::evidence::entries(project, 0, &task.id))
            .collect();
        let text = |run: &Value, key: &str| {
            run.get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        runs.sort_by_key(|run| text(run, "started"));
        let failed = runs
            .iter()
            .rev()
            .take_while(|run| run.get("exit_code").and_then(Value::as_i64) != Some(0))
            .count();
        let failed = (failed >= 2).then(|| {
            format!(
                "the last {failed} recorded runs failed [{} the latest]",
                text(&runs[runs.len() - 1], "id")
            )
        });
        let changes = crate::requirements::changes(task);
        let changed = changes.last().map(|last| {
            let times = if changes.len() == 1 {
                "once".to_string()
            } else {
                format!("{} times", changes.len())
            };
            format!(
                "what was asked changed {times}, last: {} [{}, {}]",
                quoted(&last.text, 100),
                last.id,
                day(&last.at)
            )
        });
        vec![budget, failed, changed]
    }

    // --- what the human changed --------------------------------------------------------------------------------

    /// What an agent proposed on work like this and the human chose instead. An empty fork is any of them.
    pub fn chosen(&self, fork: &str) -> Option<String> {
        self.like().into_iter().take(10).find_map(|other| {
            let taken = calls::of(&other.id);
            let (proposed, chosen) = calls::changed(&taken, fork)?;
            let at = if fork.is_empty() {
                format!(" ({})", chosen.fork)
            } else {
                String::new()
            };
            Some(format!(
                "on work like it{at} an agent proposed {}, and the human chose {}, because {} [{}]",
                quoted(&proposed.what, 100),
                quoted(&chosen.what, 100),
                one_line(&chosen.why, 120),
                other.id
            ))
        })
    }

    /// What the human changed at this fork: on work like this, else on several tasks of any kind. The words of a
    /// title miss often; that the same fork was changed again and again does not depend on them.
    pub fn before(&self, fork: &str) -> Option<String> {
        self.chosen(fork).or_else(|| {
            let found: Vec<calls::Change> = calls::changes(self.others(), util::now() - LATELY).into_iter().filter(|one| one.chosen.fork == fork).collect();
            let last = found.first().filter(|_| found.len() >= HABIT)?;
            Some(format!(
                "the human changed this call on {} other tasks, the last time from {} to {}, because {} [{}]",
                found.len(), quoted(&last.proposed.what, 100), quoted(&last.chosen.what, 100), one_line(&last.chosen.why, 120), last.task
            ))
        })
    }

    /// What was recommended on work like this when the human was asked, and what they said to it.
    pub fn answered(&self) -> Option<String> {
        let near: Vec<&Task> = self.like().into_iter().take(10).collect();
        let every = answers::of(&near);
        let one = near
            .iter()
            .find_map(|task| every.iter().rfind(|one| one.task == task.id))?;
        Some(format!(
            "on work like it an agent recommended {}, and the answer was {} [{}, {}]",
            quoted(&one.recommended, 100),
            quoted(&one.said, 200),
            one.source(),
            one.task
        ))
    }

    /// What there is to learn before the first step: what the human changed or answered on work like this, else that
    /// it failed.
    pub fn lesson(&self) -> Option<String> {
        self.chosen("").or_else(|| self.answered()).or_else(|| {
            let earlier = self.earlier();
            let one = earlier.first()?;
            Some(format!(
                "work like it, {}, {} [{}]",
                quoted(&one.task.title, 80),
                one.failed.as_ref()?,
                one.task.id
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    /// A repository with one commit, and a clock that can be set.
    struct World {
        home: Home,
        repo: PathBuf,
    }

    impl World {
        fn new(name: &str) -> Self {
            let mut home = Home::new(name);
            home.set_more("HARNESS_NOW", "2026-03-01T09:00:00Z");
            let repo = home.dir.path().join("repo");
            crate::testutil::repository(&repo);
            Self { home, repo }
        }

        fn at(&mut self, when: &str) {
            self.home.set_more("HARNESS_NOW", when);
        }

        fn task(&self, title: &str) -> Task {
            tasks::create(
                &self.repo,
                Some(&self.repo),
                title,
                "",
                "",
                None,
                true,
                &["x"],
                &[],
                &[],
                Some(false),
            )
            .unwrap()
        }

        fn write(&self, file: &str) {
            let path = self.repo.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x\n").unwrap();
        }

        fn commit(&self, subject: &str) {
            for args in [
                &["add", "-A"][..],
                &[
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@example.invalid",
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    subject,
                ],
            ] {
                assert_eq!(util::git(&self.repo, args).0, 0);
            }
        }
    }

    fn every(task: &Task) -> Vec<String> {
        let known = Known::new(Some(task), "task");
        super::super::FORKS
            .iter()
            .flat_map(|(fork, _)| known.at(fork))
            .collect()
    }

    #[test]
    fn work_with_nothing_on_record_gets_no_fact() {
        let world = World::new("facts-none-");
        world.task("Tidy the invoice list");
        let task = world.task("Add a retry to the payment client");
        assert_eq!(every(&task), Vec::<String>::new());
        assert_eq!(Known::new(Some(&task), "task").lesson(), None);
        let known = Known::new(None, "task");
        for (fork, _) in super::super::FORKS {
            assert_eq!(known.at(fork), Vec::<String>::new(), "{fork}");
        }
        // A checkout that is gone, or was never a repository, is silent too.
        let mut gone = task.clone();
        gone.root = "/nowhere/at/all".to_string();
        assert_eq!(every(&gone), Vec::<String>::new());
    }

    /// A report filed as the human's message before harness knew one is not what they asked for.
    #[test]
    fn only_the_human_asked_for_it_in_their_words() {
        let world = World::new("facts-asked-");
        let task = world.task("Add a retry to the payment client");
        let project = Project::new(&world.repo);
        let file = |text: &str| {
            let id = crate::inbox::file_as_before(&project, text, "S1");
            crate::inbox::triage_as_before(&id, "task", &task.id, "", "");
        };
        file("<agent-message from=\"a0c3\">\nThey want a retry.\n</agent-message>");
        let worth = || Known::new(Some(&task), "task").at("worth");
        assert_eq!(worth(), Vec::<String>::new());
        file("Please add a retry");
        let asked = worth().join("\n");
        assert!(
            asked.contains("in these words: “Please add a retry” [M-2, 2026-03-01]"),
            "{asked}"
        );
    }

    #[test]
    fn work_called_off_after_a_while_comes_back_and_a_slip_does_not() {
        let mut world = World::new("facts-cancelled-");
        let slip = world.task("Payment client retry");
        tasks::set_state(
            &mut tasks::load(&slip.id).unwrap(),
            "cancelled",
            "typed twice",
            None,
        )
        .unwrap();
        let next = world.task("Add a retry to the payment client");
        assert_eq!(Known::new(Some(&next), "task").lesson(), None);
        let tried = world.task("Retry in the payment client");
        world.at("2026-03-02T09:00:00Z");
        tasks::set_state(
            &mut tasks::load(&tried.id).unwrap(),
            "cancelled",
            "the bank\u{1b}[2J retries already",
            None,
        )
        .unwrap();
        let lesson = Known::new(Some(&next), "task").lesson().unwrap();
        assert!(
            lesson.contains("was called off on 2026-03-02: the bank [2J retries already")
                && lesson.contains(&tried.id),
            "{lesson}"
        );
        assert_eq!(Known::new(Some(&next), "task").at("worth").len(), 1);
        // Work on something else is told nothing.
        assert!(
            Known::new(Some(&world.task("Sort the invoice list")), "task")
                .lesson()
                .is_none()
        );
    }

    #[test]
    fn work_that_had_to_be_repaired_is_named_before_work_that_held() {
        let mut world = World::new("facts-repaired-");
        let close = |world: &World, title: &str| {
            let mut task = world.task(title);
            task.result = Some(tasks::CloseResult {
                files: vec!["src/pay.rs".to_string()],
                ..Default::default()
            });
            tasks::save(&mut task).unwrap();
            tasks::set_state(&mut task, "done", "", None).unwrap();
            task
        };
        let first = close(&world, "Retry in the payment client");
        world.at("2026-03-05T09:00:00Z");
        let held = close(&world, "Payment client retry with jitter");
        let next = world.task("Add a retry to the payment client");
        assert_eq!(
            Known::new(Some(&next), "task").lesson(),
            None,
            "both held so far"
        );
        let budget = Known::new(Some(&next), "task").at("budget");
        assert!(
            budget.len() == 1
                && budget[0].starts_with("work like it took 0s, 0s from start to close"),
            "{budget:?}"
        );
        close(&world, "Fix the double charge");
        // The one closed that day too: the repair came no earlier than its close.
        let lesson = Known::new(Some(&next), "task").lesson().unwrap();
        assert!(
            lesson.contains("repaired since: \u{201c}Fix the double charge\u{201d}")
                && [&first.id, &held.id].iter().any(|id| lesson.contains(*id)),
            "{lesson}"
        );
    }

    #[test]
    fn files_that_weigh_that_break_and_that_belong_to_somebody_are_named() {
        let world = World::new("facts-files-");
        std::fs::write(world.repo.join("CODEOWNERS"), "/api/ @acme/platform\n").unwrap();
        std::fs::create_dir_all(world.repo.join(".harness")).unwrap();
        std::fs::write(world.repo.join(".harness/project.toml"), "[project]\nid = \"demo\"\n[[dod.item]]\nid = \"u\"\ntext = \"unit\"\nrun = \"true\"\nlevel = \"unit\"\n").unwrap();
        world.write("src/orders.rs");
        world.commit("begin");
        for round in 0..3 {
            std::fs::write(world.repo.join("src/orders.rs"), format!("{round}")).unwrap();
            world.commit("fix the total of an order");
        }
        // Git's dates are the real clock's; the record's is set to match.
        let mut world = world;
        world.at(&util::iso(chrono::Utc::now()));
        let named = world.task("Round the total in src/orders.rs");
        assert_eq!(
            Known::new(Some(&named), "task").files(),
            ["src/orders.rs"],
            "what the title names, before anything changed"
        );
        let task = world.task("Round the total");
        std::fs::write(world.repo.join("src/orders.rs"), "changed").unwrap();
        world.write("api/orders.proto");
        let known = Known::new(Some(&task), "task");
        let test = known.at("test");
        assert_eq!(test.len(), 3, "{test:?}");
        assert!(
            test[0].starts_with("api/orders.proto is a contract others call by [")
                && test[1].starts_with("3 of the 4 commits to src/orders.rs"),
            "{test:?}"
        );
        assert!(
            test[2].contains("declares checks at unit, and none at integration, api, e2e"),
            "{test:?}"
        );
        let who = known.at("who");
        assert!(
            who[0].contains("belongs to platform (api/orders.proto) [CODEOWNERS]")
                && who.len() == 2,
            "{who:?}"
        );
    }

    #[test]
    fn page_setup_does_not_spend_or_reset_the_git_budget() {
        let mut world = World::new("facts-budget-");
        let task = world.task("Round the total");
        world.at("");
        let limits = crate::testutil::in_time_only(world.home.env());
        let known = Known::new(Some(&task), "task");
        let first = Instant::now() + Duration::from_secs(1);
        assert_eq!(known.git_time_left(first), PATIENCE);
        assert_eq!(known.git_time_left(first + PATIENCE / 2), PATIENCE / 2);
        assert_eq!(known.git_time_left(first + PATIENCE), Duration::ZERO);
        assert_eq!(known.git_time_left(first + PATIENCE * 2), Duration::ZERO);
        drop(limits);
        // A replay's clock stands still: what git tells does not depend on how fast the machine is.
        world.at("2026-03-01T09:00:00Z");
        let replayed = Known::new(Some(&task), "task");
        replayed.git_time_left(first);
        assert!(replayed.git_time_left(first + PATIENCE * 2) > PATIENCE);
    }

    #[test]
    fn git_that_takes_too_long_is_not_waited_for() {
        let world = World::new("facts-slow-");
        let task = world.task("Round the total");
        world.write("db/migrations/1.sql");
        let known = Known::new(Some(&task), "task");
        known.git_until.set(Instant::now()).unwrap();
        assert!(known.at("test").is_empty());
        assert_eq!(Known::new(Some(&task), "task").at("test").len(), 1);
    }
}
