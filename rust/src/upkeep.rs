//! What is due here although nobody asked today: dependencies that age, checks that pass and fail by turns, and
//! what the project declared under `[[upkeep]]`.
//!
//! Every line has a fact and says where it comes from: git, harness's own record of runs, or the declaration.
//! Nothing is looked up online, no declared command is run, no task is filed, and nothing can be ticked off by
//! hand: a passing run is what ends a rehearsal's turn.
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::{NaiveDate, TimeDelta};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::evidence::{self, CommandSpec, Evidence};
use crate::paths::{self, Project};
use crate::tasks;
use crate::util::{self, Moment, Result};

/// A lockfile nobody touched for this long is worth a look.
const LOCK_DAYS: i64 = 90;
/// How far back a check that went both ways is still news.
const TURN_DAYS: i64 = 30;
/// A dated item is due this long before its date unless it says otherwise.
const BEFORE: &str = "30d";
/// The brief names the same thing again after this long.
const AGAIN_DAYS: i64 = 30;
/// More lockfiles than this are counted, not read.
const LOCKS: usize = 20;
/// What `harness upkeep` may wait for git, and what the brief may, once a day.
pub const PATIENT: Duration = Duration::from_secs(60);
/// The brief's look is three git invocations on one budget. It is a cap, not a cost: on an idle machine
/// the three take about 20 ms together. Under contention they do not — measured over 2736 looks on a
/// loaded machine (issue #371), one invocation ran to a median of 51 ms and a 99th percentile of 167 ms,
/// and the three together to an observed worst of 462 ms. At 300 ms the look ran out on 1.9% of them and
/// the brief fell silent about upkeep that `harness upkeep` named in the same instant.
const BRIEF: Duration = Duration::from_secs(3);

const LOCKFILES: [&str; 26] = [
    "Cargo.lock",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "bun.lock",
    "bun.lockb",
    "deno.lock",
    "go.sum",
    "poetry.lock",
    "uv.lock",
    "pdm.lock",
    "Pipfile.lock",
    "Gemfile.lock",
    "composer.lock",
    "mix.lock",
    "pubspec.lock",
    "Podfile.lock",
    "Package.resolved",
    "packages.lock.json",
    "gradle.lockfile",
    "conan.lock",
    "conda-lock.yml",
    "flake.lock",
    "Chart.lock",
    ".terraform.lock.hcl",
];

/// One thing that is due.
pub struct Due {
    /// What the brief remembers having said.
    key: String,
    fact: String,
    /// How it is done, when a run is what settles it.
    run: String,
    title: String,
    when: String,
    accept: String,
    /// The open task that has it in hand.
    task: String,
}

#[derive(Default)]
pub struct Found {
    due: Vec<Due>,
    fine: Vec<String>,
    unknown: Vec<String>,
    wrong: Vec<String>,
    /// Whether git was cut off for want of time. What the look did not see then, it has not ruled out —
    /// unlike a git that answered "shallow clone", which is an answer and holds until the clone changes.
    out_of_time: bool,
}

/// Text of the repository's, as harness prints it: one line, bounded, nothing a terminal obeys.
fn plain(text: &str, limit: usize) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}')
    };
    util::one_line(
        &text
            .chars()
            .map(|c| if hidden(c) { ' ' } else { c })
            .collect::<String>(),
        limit,
    )
}

fn days(count: i64) -> String {
    if count == 1 {
        "1 day".to_string()
    } else {
        format!("{count} days")
    }
}

pub fn look(project: &Project, patience: Duration) -> Found {
    let mut found = Found::default();
    let now = util::now();
    // What somebody declared comes first: they said it matters. Age alone comes last.
    let rows = evidence::index_rows(&project.id());
    declared(project, &rows, now, &mut found);
    by_turns(project, &rows, now, &mut found);
    let cut_off = lockfiles(project, patience, now, &mut found);
    found.out_of_time = cut_off;
    let open = tasks::all_tasks().unwrap_or_default();
    for due in &mut found.due {
        due.task = open
            .iter()
            .find(|task| {
                task.title == due.title
                    && tasks::OPEN_STATES.contains(&task.state.as_str())
                    && Project::lenient(&task.root).id() == project.id()
            })
            .map(|task| task.id.clone())
            .unwrap_or_default();
    }
    found
}

// --- dependencies ----------------------------------------------------------------------------------------

/// The tracked lockfiles by the age of the last commit that touched them. Answers whether git was cut off
/// for want of time, which is the one silence the look may not take for an answer.
fn lockfiles(project: &Project, patience: Duration, now: Moment, found: &mut Found) -> bool {
    let until = Instant::now() + patience;
    // A clone without all its objects would fetch the missing ones: harness looks nothing up online.
    let offline = [("GIT_NO_LAZY_FETCH".to_string(), "1".to_string())];
    let cut_off = std::cell::Cell::new(false);
    let git = |args: &[&str]| {
        let (code, out, err) = util::git_timed(
            &project.root,
            args,
            until.saturating_duration_since(Instant::now()),
            &offline,
        );
        // `util::capture_raw` says so in as many words, and only for a child it had to kill itself.
        cut_off.set(cut_off.get() || (code != 0 && err.contains("timed out after")));
        (code == 0).then_some(out)
    };
    let globs: Vec<String> = LOCKFILES
        .iter()
        .map(|name| format!(":(glob)**/{name}"))
        .collect();
    let mut list = vec!["ls-files", "-z", "--"];
    list.extend(globs.iter().map(String::as_str));
    let Some(listed) = git(&list) else {
        found
            .unknown
            .push("dependencies: git did not list the files here".to_string());
        return cut_off.get();
    };
    let files: Vec<&str> = listed
        .split('\0')
        .filter(|path| {
            !path.is_empty()
                && !crate::fundamentals::is_sample(path)
                && !crate::fundamentals::is_made(path)
        })
        .collect();
    if files.is_empty() {
        found.fine.push("no lockfile is tracked".to_string());
        return cut_off.get();
    }
    if git(&["rev-parse", "--is-shallow-repository"]).as_deref() != Some("false") {
        found.unknown.push(format!(
            "dependencies: this clone does not have the whole history, so when {} last changed is not known (`git fetch --unshallow` brings it)",
            plain(files[0], 120)
        ));
        return cut_off.get();
    }
    let mut fresh = 0;
    for file in files.iter().take(LOCKS) {
        let shown = plain(file, 160);
        let last = git(&[
            "--literal-pathspecs",
            "log",
            "-1",
            "--no-show-signature",
            "--format=%ct %h",
            "HEAD",
            "--",
            file,
        ]);
        let read = last.as_deref().and_then(|line| {
            let (at, commit) = line.trim().split_once(' ')?;
            Some((
                chrono::DateTime::from_timestamp(at.parse().ok()?, 0)?,
                commit.to_string(),
            ))
        });
        let Some((at, commit)) = read else {
            found
                .unknown
                .push(format!("dependencies: git gave no date for {shown}"));
            continue;
        };
        let age = (now - at).num_days();
        if age <= LOCK_DAYS {
            fresh += 1;
            continue;
        }
        found.due.push(Due {
            key: format!("lock {file}"),
            fact: format!("{shown} has not changed for {}: last commit {commit}, {} (git)", days(age), at.format("%Y-%m-%d")),
            run: String::new(),
            title: format!("Look at the dependencies in {shown}"),
            when: "14d".to_string(),
            accept: format!("{shown} is brought up to date and the gate passes, or why it stays is written down"),
            task: String::new(),
        });
    }
    if files.len() > LOCKS {
        found.unknown.push(format!(
            "dependencies: {} more lockfiles were not read",
            files.len() - LOCKS
        ));
    }
    if fresh > 0 {
        found.fine.push(format!(
            "{fresh} lockfile(s) changed in the last {LOCK_DAYS} days"
        ));
    }
    cut_off.get()
}

// --- checks that go both ways ----------------------------------------------------------------------------

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn at(row: &Value) -> Option<Moment> {
    util::parse_iso(text(row, "at")).ok()
}

fn id(row: &Value) -> Option<&str> {
    Some(text(row, "id")).filter(|id| id.starts_with("E-") && !id.contains(['/', '\\']))
}

/// Whether the run was on exactly one commit's content and came to an end of its own. One that was stopped or
/// never started says nothing about the check.
fn comparable(run: &Evidence) -> bool {
    run.dirty == Some(false)
        && !run.head.is_empty()
        && run.layerfs.is_none()
        && !run.timed_out
        && run.exit_code >= 0
        && ![126, 127, 130, 137, 143].contains(&run.exit_code)
}

/// The same command on the same commit, with nothing uncommitted, that both passed and failed.
fn by_turns(project: &Project, rows: &[Value], now: Moment, found: &mut Found) {
    let since = now - TimeDelta::days(TURN_DAYS);
    let mut suspects: BTreeMap<(&str, &str), Vec<&Value>> = BTreeMap::new();
    for row in rows
        .iter()
        .filter(|row| at(row).is_some_and(|at| at >= since))
    {
        suspects
            .entry((text(row, "command"), text(row, "head")))
            .or_default()
            .push(row);
    }
    // The index has a short command and no word about uncommitted changes: the records decide.
    let mut same: BTreeMap<String, Vec<Evidence>> = BTreeMap::new();
    for rows in suspects.into_values() {
        let passed = |row: &&Value| row.get("exit_code").and_then(Value::as_i64) == Some(0);
        if !rows.iter().any(passed) || rows.iter().all(passed) {
            continue;
        }
        for run in rows
            .iter()
            .filter_map(|row| evidence::load(project, id(row)?).ok())
            .filter(comparable)
        {
            // Two records are about the same check only when what ran inside them agrees too (#458):
            // a script whose inner argv differed (a quiet flag that hides per-test lines, and no
            // other difference) is not a check that went both ways. An older record carries no
            // `argv`, which compares equal to another's empty list.
            let about = serde_json::json!([
                run.command,
                run.cwd,
                run.head,
                run.platform,
                run.under_test,
                run.argv
            ]);
            same.entry(about.to_string()).or_default().push(run);
        }
    }
    let mut told: BTreeMap<(String, String), Vec<Evidence>> = BTreeMap::new();
    for runs in same.into_values().filter(|runs| {
        runs.iter().any(|run| run.exit_code == 0) && runs.iter().any(|run| run.exit_code != 0)
    }) {
        // One line for a command, with the commit it failed on last.
        let failed = |runs: &[Evidence]| {
            runs.iter()
                .filter(|run| run.exit_code != 0)
                .map(|run| run.started.clone())
                .max()
        };
        let known = told
            .entry((runs[0].command.clone(), runs[0].cwd.clone()))
            .or_default();
        if failed(&runs) > failed(known) {
            *known = runs;
        }
    }
    if told.is_empty() {
        found.fine.push(format!(
            "no check went both ways on one commit in {TURN_DAYS} days"
        ));
    }
    for ((command, cwd), runs) in told {
        let (passed, failed): (Vec<_>, Vec<_>) = runs.iter().partition(|run| run.exit_code == 0);
        let shown = plain(&command, 80);
        let last = |runs: &[&Evidence]| {
            runs.iter()
                .max_by_key(|run| run.started.clone())
                .map(|run| run.id.clone())
                .unwrap_or_default()
        };
        found.due.push(Due {
            key: format!("turns {}", util::digest(&format!("{command}\0{cwd}"), 12)),
            fact: format!(
                "`{shown}` passed {} and failed {} on commit {}, with nothing uncommitted: {} passed, {} failed (harness's record)",
                times(passed.len()), times(failed.len()), util::truncate(&runs[0].head, 13).trim_end_matches('…'), last(&passed), last(&failed)
            ),
            run: String::new(),
            title: format!("Find why `{shown}` passes and fails on the same commit"),
            when: "7d".to_string(),
            accept: "The cause is named with the run that shows it, and is gone".to_string(),
            task: String::new(),
        });
    }
}

fn times(count: usize) -> String {
    if count == 1 {
        "once".to_string()
    } else {
        format!("{count} times")
    }
}

// --- declared ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Declared {
    name: String,
    every: String,
    check: String,
    until: String,
    before: String,
    /// Who can run it, or looks after it, when not everybody can.
    who: String,
}

enum Turn {
    Every(TimeDelta),
    Until(NaiveDate, TimeDelta),
}

impl Declared {
    /// The entry as harness can use it, or what is wrong with it.
    fn read(raw: &Value) -> std::result::Result<(Self, Turn), String> {
        let entry: Self = serde_json::from_value(raw.clone()).map_err(|error| error.to_string())?;
        for (key, value, limit) in [
            ("name", &entry.name, 80),
            ("check", &entry.check, 400),
            ("who", &entry.who, 80),
        ] {
            if plain(value, limit) != *value {
                return Err(format!(
                    "`{key}` is one line of plain text, at most {limit} characters"
                ));
            }
        }
        if entry.name.is_empty() {
            return Err("`name` is missing".to_string());
        }
        let span = |key: &str, text: &str| match util::parse_duration(text) {
            Ok(span) if (1..=3650).contains(&span.num_days()) => Ok(span),
            _ => Err(format!(
                "`{key}` is a number of days or weeks (90d, 12w), not `{}`",
                plain(text, 40)
            )),
        };
        let turn = match (entry.every.is_empty(), entry.until.is_empty()) {
            (false, true) if entry.check.is_empty() => {
                return Err(
                    "`every` needs `check`, the command whose passing run is the fact".to_string(),
                )
            }
            (false, true) if !entry.before.is_empty() => {
                return Err("`before` goes with `until`".to_string())
            }
            (false, true) => Turn::Every(span("every", &entry.every)?),
            (true, false) if !entry.check.is_empty() => {
                return Err("`until` takes no `check`: a command goes with `every`".to_string())
            }
            (true, false) => Turn::Until(
                NaiveDate::parse_from_str(&entry.until, "%Y-%m-%d").map_err(|_| {
                    format!(
                        "`until` is a date such as 2027-03-01, not `{}`",
                        plain(&entry.until, 40)
                    )
                })?,
                span(
                    "before",
                    if entry.before.is_empty() {
                        BEFORE
                    } else {
                        &entry.before
                    },
                )?,
            ),
            _ => return Err("it needs either `every` and `check`, or `until`".to_string()),
        };
        Ok((entry, turn))
    }
}

/// The usable entries of `[[upkeep]]` by name, as written, and what is wrong with the others. The contract keeps
/// the first: taking one out, or moving its date, is the human's to accept ([`crate::contract`]).
pub fn entries(raw: &Value) -> (Map<String, Value>, Vec<String>) {
    let (mut sound, mut wrong) = (Map::new(), Vec::new());
    let list = match raw {
        Value::Null => return (sound, wrong),
        Value::Array(list) => list,
        _ => return (sound, vec!["write each item as `[[upkeep]]`".to_string()]),
    };
    for (at, raw) in list.iter().enumerate() {
        let name = plain(text(raw, "name"), 80);
        let named = if name.is_empty() {
            format!("item {}", at + 1)
        } else {
            format!("`{name}`")
        };
        match Declared::read(raw) {
            Err(why) => wrong.push(format!("{named}: {}", plain(&why, 200))),
            Ok(_) if sound.contains_key(&name) => wrong.push(format!(
                "{named}: the name is used twice; the first one counts"
            )),
            Ok(_) => {
                sound.insert(name, raw.clone());
            }
        }
    }
    (sound, wrong)
}

/// The latest run of exactly `check` in the project's root, and the latest that passed.
fn last_runs(
    project: &Project,
    rows: &[Value],
    check: &str,
) -> (Option<Evidence>, Option<Evidence>) {
    let short = util::one_line(check, 160);
    let mut runs = rows
        .iter()
        .rev()
        .filter(|row| text(row, "command") == short)
        .filter_map(|row| evidence::load_intact(project, id(row)?).ok())
        .filter(|run| run.command == check && run.cwd == "." && run.layerfs.is_none());
    let last = runs.next();
    let passed = |run: &Evidence| run.exit_code == 0 && !run.timed_out;
    let good = if last.as_ref().is_some_and(passed) {
        last.clone()
    } else {
        runs.find(passed)
    };
    (last, good)
}

fn declared(project: &Project, rows: &[Value], now: Moment, found: &mut Found) {
    let raw = project
        .config()
        .map(|config| config.upkeep.clone())
        .unwrap_or_default();
    found.wrong = entries(&raw).1;
    let kept = crate::config::load_engineer()
        .map(|engineer| engineer.retention.evidence_days)
        .unwrap_or(i64::MAX);
    // As accepted: what somebody took out of the file still counts until the human lets it go.
    let terms = crate::contract::in_force(project);
    let mut fine = 0;
    for raw in terms
        .get("upkeep")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(Map::values)
    {
        let Ok((entry, turn)) = Declared::read(raw) else {
            continue;
        };
        let name = &entry.name;
        let who = if entry.who.is_empty() {
            String::new()
        } else {
            format!(". Ask {}", entry.who)
        };
        let (fact, run, title, when) = match turn {
            Turn::Every(every) => {
                let (last, good) = last_runs(project, rows, &entry.check);
                let good = good.map(|run| {
                    (
                        util::parse_iso(&run.started).unwrap_or(Moment::MIN_UTC),
                        run,
                    )
                });
                let mut fact = match &good {
                    Some((at, run)) => format!(
                        "last passed {} ago ({})",
                        days((now - *at).num_days()),
                        run.id
                    ),
                    None => "no passing run of it is on record".to_string(),
                };
                match last.filter(|run| good.as_ref().is_none_or(|(_, passed)| passed.id != run.id))
                {
                    Some(run) => fact += &format!(", and its latest run failed ({})", run.id),
                    None if good.as_ref().is_some_and(|(at, _)| now - *at <= every) => {
                        fine += 1;
                        continue;
                    }
                    None => {}
                }
                if good.is_none() && every.num_days() > kept {
                    fact += &format!("; runs are kept {kept} days here, less than `every`: see `[retention] evidence_days`");
                }
                let run = evidence::shown_command(&CommandSpec::Args(util::strings(&[
                    "harness",
                    "prove",
                    "--",
                    &entry.check,
                ])));
                (
                    format!("{fact}; due every {} (harness's record){who}", entry.every),
                    run,
                    format!("Upkeep: {name}"),
                    "7d".to_string(),
                )
            }
            Turn::Until(date, before) => {
                let left = (date - now.date_naive()).num_days();
                if left > before.num_days() {
                    fine += 1;
                    continue;
                }
                let fact = if left < 0 {
                    format!("ended {} ago", days(-left))
                } else {
                    format!("ends in {}", days(left))
                };
                let when = if left > 0 {
                    entry.until.clone()
                } else {
                    "1d".to_string()
                };
                (format!("{fact}, on {date} (declared in .harness/project.toml; harness did not look at the thing itself){who}"), String::new(), format!("Upkeep: {name}, ends {date}"), when)
            }
        };
        let accept = if run.is_empty() {
            format!("{name} is renewed and its new date is declared")
        } else {
            format!("A passing run of the declared check of {name} is on record")
        };
        found.due.push(Due {
            key: format!("declared {name}"),
            fact: format!("{name}: {fact}"),
            run,
            title,
            when,
            accept,
            task: String::new(),
        });
    }
    found.fine.push(match fine {
        0 => "no `[[upkeep]]` is declared".to_string(),
        _ => format!("{fine} declared item(s) in their period"),
    });
    if !project.problem().is_empty() {
        found.wrong.push(format!(
            "the file cannot be read: {}",
            plain(&project.problem(), 200)
        ));
    }
}

// --- telling ----------------------------------------------------------------------------------------------

/// The page `harness upkeep` prints; one line when nothing is due and nothing is wrong.
pub fn render(found: &Found) -> String {
    let mut out = Vec::new();
    if found.due.is_empty() {
        out.push(format!("Nothing is due here: {}.", found.fine.join("; ")));
    } else {
        out.push(format!("Due here: {}. Nothing is run or filed by itself: whether one becomes a task is the human's to say.", found.due.len()));
    }
    for (at, due) in found.due.iter().enumerate() {
        out.push(format!("\n{}. {}", at + 1, due.fact));
        if !due.run.is_empty() {
            out.push(format!("   run:  {}", due.run));
        }
        out.push(if due.task.is_empty() {
            let words = [
                "harness",
                "task",
                "new",
                &due.title,
                "--due",
                &due.when,
                "--dod",
                &due.accept,
                "--no-focus",
            ];
            format!(
                "   task: {}",
                evidence::shown_command(&CommandSpec::Args(util::strings(&words)))
            )
        } else {
            format!("   in hand: {}", due.task)
        });
    }
    if found.due.iter().any(|due| due.key.starts_with("lock ")) {
        out.push("\nWhether a newer or a vulnerable version exists is not known here: harness looks nothing up online.".to_string());
    }
    // One line when there is nothing else to say.
    if found.due.is_empty() && !found.unknown.is_empty() {
        out[0] += &format!(" No data on {}.", found.unknown.join("; "));
    } else {
        out.extend(
            found
                .unknown
                .iter()
                .map(|what| format!("\nNo data on {what}.")),
        );
    }
    out.extend(
        found
            .wrong
            .iter()
            .map(|what| format!("\nWrong in .harness/project.toml, [[upkeep]] {what}")),
    );
    out.join("\n")
}

/// When the brief last looked in this checkout, and when it named what.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Told {
    looked: String,
    said: BTreeMap<String, String>,
}

/// A line for the brief, and what it speaks of.
pub struct Line {
    pub text: String,
    path: PathBuf,
    told: Told,
}

impl Line {
    /// The line was shown: what it names is not named again for a month.
    pub fn shown(self) {
        let _ = util::write_json(
            &self.path,
            &serde_json::to_value(&self.told).unwrap_or_default(),
            util::DEFAULT_MODE,
        );
    }
}

/// At most one line for the session brief. It looks once a day in a checkout, and speaks only when something is due
/// that it has not named in the last month and that no open task has in hand. A clone git cannot date stays
/// silent; a git cut off by the budget stays silent too, but does not spend the day's look on it.
pub fn brief_line(project: &Project) -> Option<Line> {
    brief_line_with(project, util::patience(BRIEF))
}

/// The brief's upkeep line, with the budget the look is given. The budget is a parameter so a test can
/// hand it a look that cannot finish.
fn brief_line_with(project: &Project, patience: Duration) -> Option<Line> {
    let path = paths::project_state_dir(&project.id())
        .join("checkouts")
        .join(paths::checkout(&project.root))
        .join("upkeep.json");
    let now = util::now();
    let within = |text: &str, days: i64| {
        util::parse_iso(text)
            .is_ok_and(|at| (TimeDelta::zero()..TimeDelta::days(days)).contains(&(now - at)))
    };
    let mut told: Told = util::read_json(&path)
        .ok()
        .flatten()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();
    if within(&told.looked, 1) {
        return None;
    }
    let found = look(project, patience);
    let mut open: Vec<(String, String)> = found
        .due
        .iter()
        .filter(|due| due.task.is_empty())
        .map(|due| (due.key.clone(), due.fact.clone()))
        .collect();
    open.extend(found.wrong.iter().map(|what| {
        (
            format!("wrong {what}"),
            format!("wrong in [[upkeep]]: {what}"),
        )
    }));
    let keys: BTreeSet<&String> = open.iter().map(|(key, _)| key).collect();
    // A look that was cut off for want of time has ruled nothing out, so it does not count as the day's
    // look: without this, one loaded moment buys a day of silence about upkeep that is really due.
    if !found.out_of_time {
        told.looked = util::iso(now);
    }
    // A git that did not answer has not said that a lockfile is up to date.
    let unsaid = |key: &String| key.starts_with("lock ") && !found.unknown.is_empty();
    told.said
        .retain(|key, at| (keys.contains(key) || unsaid(key)) && within(at, AGAIN_DAYS));
    let new: Vec<&(String, String)> = open
        .iter()
        .filter(|(key, _)| !told.said.contains_key(key))
        .collect();
    let line = new.first().map(|(_, fact)| {
        let more = if open.len() > 1 {
            format!(" (+{} more)", open.len() - 1)
        } else {
            String::new()
        };
        format!(
            "Upkeep due, tell the human: {}{more} — `harness upkeep`.",
            util::truncate(fact, 140)
        )
    });
    // Remember the look first; without that every session would pay for one, so say nothing then.
    let looked: Result<()> = util::write_json(
        &path,
        &serde_json::to_value(&told).unwrap_or_default(),
        util::DEFAULT_MODE,
    );
    let text = line.filter(|_| looked.is_ok())?;
    told.said
        .extend(open.iter().map(|(key, _)| (key.clone(), util::iso(now))));
    Some(Line { text, path, told })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository with one lockfile, committed `at`, in `home`'s scratch machine.
    fn checkout(home: &crate::testutil::Home, at: &str) -> Project {
        let root = home.dir.path().join("repo");
        crate::testutil::repository(&root);
        std::fs::write(root.join("Cargo.lock"), "x\n").expect("write the lockfile");
        let dated = [
            ("GIT_AUTHOR_DATE".to_string(), at.to_string()),
            ("GIT_COMMITTER_DATE".to_string(), at.to_string()),
        ];
        for args in [
            vec!["git", "add", "-A"],
            vec![
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "lock",
            ],
        ] {
            util::capture(&util::strings(&args), &root, util::GIT_TIMEOUT, &dated);
        }
        Project::new(root)
    }

    /// The brief's look is on a budget, and a look that ran out of it has ruled nothing out: it must not
    /// count as the day's look, or one loaded moment buys a day of silence about upkeep that is due. See
    /// issue #371, where a 300 ms budget went silent on 1.9% of looks under contention.
    #[test]
    fn a_look_that_ran_out_of_time_is_not_counted_as_the_days_look() {
        let mut home = crate::testutil::Home::new("upkeep-budget-");
        home.set_more("HARNESS_NOW", "2026-12-20T10:00:00Z");
        let project = checkout(&home, "2026-07-01T00:00:00Z");
        let path = paths::project_state_dir(&project.id())
            .join("checkouts")
            .join(paths::checkout(&project.root))
            .join("upkeep.json");

        // No time at all: git is cut off, the look knows nothing, and no day is recorded.
        let found = look(&project, Duration::ZERO);
        assert!(
            found.out_of_time,
            "a look given no time at all was not cut off"
        );
        assert!(brief_line_with(&project, Duration::ZERO).is_none());
        let told: Told = util::read_json(&path)
            .ok()
            .flatten()
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default();
        assert!(
            told.looked.is_empty(),
            "the cut-off look was recorded as the day's: {:?}",
            told.looked
        );

        // The same moment with time to look: the line, and now the day is its own.
        let line = brief_line_with(&project, PATIENT).expect("a line");
        assert!(
            line.text.contains("Upkeep due") && line.text.contains("Cargo.lock"),
            "{}",
            line.text
        );
        let told: Told = util::read_json(&path)
            .ok()
            .flatten()
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default();
        assert_eq!(told.looked, "2026-12-20T10:00:00Z");
    }

    fn read(text: &str) -> (Vec<String>, Vec<String>) {
        let raw = crate::config::parse_toml(std::path::Path::new("project.toml"), text).unwrap();
        let (sound, wrong) = entries(raw.get("upkeep").unwrap_or(&Value::Null));
        (sound.keys().cloned().collect(), wrong)
    }

    #[test]
    fn a_wrong_item_is_named_and_hides_no_other() {
        let good = "[[upkeep]]\nname = \"good\"\nevery = \"12w\"\ncheck = \"make rehearse\"\n";
        for (item, told) in [
            (
                "name = \"x\"\nevery = \"90d\"",
                "`x`: `every` needs `check`",
            ),
            (
                "name = \"x\"\nevery = \"3m\"\ncheck = \"c\"",
                "days or weeks",
            ),
            (
                "name = \"x\"\nevery = \"0d\"\ncheck = \"c\"",
                "days or weeks",
            ),
            (
                "name = \"x\"\nevery = \"99999999999d\"\ncheck = \"c\"",
                "days or weeks",
            ),
            (
                "name = \"x\"\nevery = 90\ncheck = \"c\"",
                "`x`: invalid type",
            ),
            (
                "name = \"x\"\nevery = \"9d\"\nbefore = \"9d\"\ncheck = \"c\"",
                "`before` goes with `until`",
            ),
            ("name = \"x\"\nuntil = \"2027-02-30\"", "`until` is a date"),
            (
                "name = \"x\"\nuntil = \"2027-02-03\"\ncheck = \"c\"",
                "`until` takes no `check`",
            ),
            (
                "name = \"x\"\nevery = \"9d\"\nuntil = \"2027-02-03\"\ncheck = \"c\"",
                "either",
            ),
            ("name = \"x\"", "either"),
            ("every = \"9d\"\ncheck = \"c\"", "item 1: `name` is missing"),
            (
                "name = \"x\"\nevery = \"9d\"\ncheck = \"c\\nrm -rf /\"",
                "`check` is one line",
            ),
            (
                "name = \"\\u001b[2Jx\"\nevery = \"9d\"\ncheck = \"c\"",
                "`name` is one line",
            ),
            (
                "name = \"x\"\nevery = \"9d\"\ncheck = \"c\"\ndone = true",
                "unknown field `done`",
            ),
        ] {
            let (sound, wrong) = read(&format!("[[upkeep]]\n{item}\n{good}"));
            assert_eq!(sound, ["good"], "{item}");
            assert!(
                wrong.len() == 1 && wrong[0].contains(told),
                "{item}: {wrong:?}"
            );
            assert!(!wrong[0].contains('\u{1b}'));
        }
        let (sound, wrong) = read(&format!(
            "{good}{good}[[upkeep]]\nname = \"tls\"\nuntil = 2027-03-01\n"
        ));
        assert_eq!(
            (sound.len(), wrong.len()),
            (2, 1),
            "a name is used once; a date needs no quotes"
        );
        assert!(read("upkeep = \"soon\"").1[0].contains("[[upkeep]]"));
        assert!(read("[upkeep]\nname = \"x\"").1[0].contains("[[upkeep]]"));
        assert_eq!(read(""), (vec![], vec![]));
    }

    #[test]
    fn only_runs_that_ended_by_themselves_on_one_commit_are_compared() {
        let run = Evidence {
            head: "a".repeat(40),
            dirty: Some(false),
            exit_code: 1,
            ..Evidence::default()
        };
        assert!(comparable(&run));
        assert!(!comparable(&Evidence {
            dirty: Some(true),
            ..run.clone()
        }));
        assert!(
            !comparable(&Evidence {
                dirty: None,
                ..run.clone()
            }),
            "not known is not clean"
        );
        assert!(!comparable(&Evidence {
            head: String::new(),
            ..run.clone()
        }));
        assert!(!comparable(&Evidence {
            timed_out: true,
            exit_code: 124,
            ..run.clone()
        }));
        for stopped in [127, 126, 130, 137, 143, -9] {
            assert!(
                !comparable(&Evidence {
                    exit_code: stopped,
                    ..run.clone()
                }),
                "{stopped}"
            );
        }
    }
}
