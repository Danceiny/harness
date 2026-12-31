//! What the work cost by task and by tier: tokens, cost and time, the main sessions included.
//!
//! Everything is read when the report is asked for, from what the agent tools wrote themselves. A delegated run
//! is read from the tool's structured output, or from the transcript of the session it opened; a main session
//! from its transcript (Claude Code) or from the figures its hook reported (Codex). What nobody reported is
//! unknown, never zero.
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{json, Value};

use crate::config::{self, EngineerConfig};
use crate::economics::ledger::{self, Pricing, Usage};
use crate::economics::meter::{self, Observed};
use crate::paths::{self, Project};
use crate::util::{self, Moment, Result};
use crate::{evidence, journal, tasks};

/// The variable that tells a child session which run it is; both ends keep it.
pub const RUN: &str = "HARNESS_RUN";
/// Under this much known, no share is quoted.
const COVERAGE: i64 = 90;
/// Output of the strong tier on editing and running, in one task, before anybody is told.
const WORTH_A_NOTE: i64 = 20_000;
/// The tools that carry out what has been decided.
const EXECUTION: [&str; 7] = [
    "Edit",
    "Write",
    "MultiEdit",
    "NotebookEdit",
    "Bash",
    "apply_patch",
    "shell",
];

/// One line of the report: a tier's work on a task.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Row {
    /// Empty: no task was in hand.
    pub task: String,
    pub tier: String,
    pub delegated: bool,
    /// Delegated runs, or main sessions that worked on it.
    pub runs: usize,
    /// Those of `runs` whose tokens are not all known.
    pub unknown: usize,
    pub models: BTreeSet<String>,
    /// What is known; absent when nothing is.
    pub tokens: Option<Usage>,
    /// What the tool itself said it cost.
    pub cost_usd: Option<f64>,
    /// Runs or sessions with no cost reported.
    pub cost_unknown: usize,
    /// From a price list, for what the tool gave no cost for.
    pub estimated_usd: Option<f64>,
    pub seconds: Option<i64>,
    /// Delegated runs that failed, were discarded, or had the same order given again.
    pub redone: usize,
    #[serde(skip)]
    execution: i64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    pub days: i64,
    pub rows: Vec<Row>,
    /// Delegated runs and main sessions seen, and those whose tokens are all known.
    pub sources: usize,
    pub known: usize,
    pub coverage_percent: Option<i64>,
    /// Output tokens of `flash` over all known output tokens; absent under the coverage worth quoting.
    pub flash_share_percent: Option<i64>,
    pub notes: Vec<String>,
}

struct Session {
    name: String,
    agent: String,
    run: String,
    model: String,
    turn: String,
    turn_task: String,
    transcripts: Vec<PathBuf>,
    has_transcript: bool,
}

/// The file the model requests of a Codex session are kept in, one line for each.
fn calls_file(project: &Project, session: &str) -> PathBuf {
    paths::home()
        .join("usage")
        .join(project.id())
        .join(format!("{}.jsonl", tasks::normalize_session(session)))
}

/// Keep one model request the tool's hook reported.
pub fn keep_call(project: &Project, session: &str, call: &Observed) -> Result<()> {
    let file = calls_file(project, session);
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|error| util::HarnessError::new(error.to_string()))?;
    }
    let line = json!({
        "at": util::iso(util::now()), "id": call.id, "model": call.model, "subagent": call.subagent, "usage": call.usage,
    });
    util::append_jsonl(&file, &line)
}

/// The transcripts of the subagents of a session, which Claude Code writes beside its own.
pub fn subagent_files(transcript: &Path) -> Vec<PathBuf> {
    let folder = transcript.with_extension("").join("subagents");
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|end| end == "jsonl"))
        .collect();
    files.sort();
    files
}

fn sessions(project: &Project, since: &str) -> Vec<Session> {
    let mut found = Vec::new();
    let entries = std::fs::read_dir(paths::home().join("sessions").join(project.id()))
        .into_iter()
        .flatten()
        .flatten();
    let paths: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
    // Side by side: an import may have put hundreds there.
    let states = crate::sessions::sources::together(&paths, |path| util::read_json(path));
    for (path, state) in paths.iter().zip(states) {
        let Ok(Some(state)) = state else { continue };
        let text = |key: &str| state[key].as_str().unwrap_or_default().to_string();
        let ended = text("ended");
        // What an import brought in is not harness's work, and to read it all takes minutes.
        if (!ended.is_empty() && ended.as_str() < since) || crate::sessions::only_imported(&state) {
            continue;
        }
        let Some(name) = path
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            continue;
        };
        // The tool's own file has everything; the kept copies are for when it is gone.
        let live = PathBuf::from(text("transcript"));
        let mut transcripts = Vec::new();
        if live.is_file() {
            transcripts.extend(subagent_files(&live));
            transcripts.insert(0, live);
        } else if !text("kept").is_empty() {
            transcripts.push(PathBuf::from(text("kept")));
            transcripts.extend(
                state["kept_subagents"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(PathBuf::from),
            );
        }
        found.push(Session {
            name,
            agent: text("agent"),
            run: text("run"),
            model: text("model"),
            turn: text("turn"),
            turn_task: text("turn_task"),
            has_transcript: !transcripts.is_empty(),
            transcripts,
        });
    }
    found.sort_by(|one, other| one.name.cmp(&other.name));
    found
}

/// The model calls of a session, or None when the tool leaves no record that can be read.
fn calls_of(project: &Project, session: &Session) -> Option<Vec<Observed>> {
    if session.agent == "claude" && session.has_transcript {
        let mut calls = Vec::new();
        for file in &session.transcripts {
            if file.extension().is_some_and(|ext| ext == "jsonl") && file.is_file() {
                let stream =
                    std::io::BufReader::with_capacity(256 * 1024, std::fs::File::open(file).ok()?);
                calls.extend(meter::read_claude_stream(stream, None).ok()?);
            } else {
                calls.extend(meter::read_claude_lines(
                    &crate::transcript_archive::read_kept(file).ok()?,
                    None,
                ));
            }
        }
        return Some(calls);
    }
    let file = calls_file(project, &session.name);
    file.is_file().then(|| {
        util::read_jsonl(&file)
            .into_iter()
            .map(|line| Observed {
                tool: session.agent.clone(),
                id: line["id"].as_str().unwrap_or_default().to_string(),
                model: line["model"].as_str().unwrap_or_default().to_string(),
                subagent: line["subagent"].as_str().unwrap_or_default().to_string(),
                usage: serde_json::from_value(line["usage"].clone()).ok(),
                at: line["at"].as_str().unwrap_or_default().to_string(),
                ..Observed::default()
            })
            .collect()
    })
}

/// What a tool's structured output says of the run: tokens, cost, the session it was.
fn from_output(text: &str) -> Option<(Option<Usage>, Option<f64>, String)> {
    let result = std::iter::once(text.trim())
        .chain(text.lines().rev().map(str::trim))
        .filter(|part| part.starts_with('{'))
        .filter_map(|part| serde_json::from_str::<Value>(part).ok())
        .find(|value| value["type"] == "result")?;
    let count = |key: &str| result["usage"][key].as_i64();
    let usage =
        (count("input_tokens").is_some() && count("output_tokens").is_some()).then(|| Usage {
            input: count("input_tokens").unwrap_or(0),
            output: count("output_tokens").unwrap_or(0),
            cache_read: count("cache_read_input_tokens").unwrap_or(0),
            cache_write: count("cache_creation_input_tokens").unwrap_or(0),
        });
    let session = result["session_id"]
        .as_str()
        .map(tasks::normalize_session)
        .unwrap_or_default();
    Some((usage, result["total_cost_usd"].as_f64(), session))
}

/// The tier a model belongs to: the one whose name for it the model's own name holds, `other` when none does.
fn tier_of(model: &str, cfg: &EngineerConfig) -> String {
    let model = model.to_lowercase();
    cfg.tiers
        .iter()
        .filter(|(_, tier)| !tier.model.is_empty() && model.contains(&tier.model.to_lowercase()))
        .max_by_key(|(_, tier)| tier.model.len())
        .map_or("other".to_string(), |(name, _)| name.clone())
}

/// Which task a session had in hand, from when: the moments that changed it, oldest first.
fn in_hand(session: &Session, events: &[Value]) -> Vec<(Moment, String)> {
    let mut moments: Vec<(Moment, String)> = Vec::new();
    let mut changes: Vec<(Moment, String)> = Vec::new();
    let mut current = String::new();
    for event in events
        .iter()
        .filter(|event| event["session"] == session.name.as_str())
    {
        let Ok(at) = util::parse_iso(event["ts"].as_str().unwrap_or_default()) else {
            continue;
        };
        let task = event["task"].as_str().unwrap_or_default();
        match event["kind"].as_str().unwrap_or_default() {
            "turn" if event.get("task").is_some() => {
                // Written at its end; it speaks of its beginning.
                moments.push((
                    at - chrono::TimeDelta::seconds(event["duration_s"].as_i64().unwrap_or(0)),
                    task.to_string(),
                ));
            }
            "task.new" | "task.state" if event["state"] == "active" => {
                current = task.to_string();
                changes.push((at, current.clone()));
            }
            "task.state" if task == current => {
                current.clear();
                changes.push((at, String::new()));
            }
            _ => {}
        }
    }
    if let Ok(at) = util::parse_iso(&session.turn) {
        moments.push((at, session.turn_task.clone()));
    }
    moments.extend(changes);
    // Times are whole seconds: what changed the task in the second a turn began came after it began.
    moments.sort_by_key(|(at, _)| *at);
    moments
}

fn task_at(moments: &[(Moment, String)], at: Option<Moment>) -> String {
    let Some(at) = at else { return String::new() };
    moments
        .iter()
        .rev()
        .find(|(from, _)| *from <= at)
        .map(|(_, task)| task.clone())
        .unwrap_or_default()
}

/// The seconds of a session's turns, by the task in hand.
fn time_of(
    session: &Session,
    events: &[Value],
    moments: &[(Moment, String)],
) -> BTreeMap<String, i64> {
    let mut spent = BTreeMap::new();
    for event in events
        .iter()
        .filter(|event| event["kind"] == "turn" && event["session"] == session.name.as_str())
    {
        let Ok(end) = util::parse_iso(event["ts"].as_str().unwrap_or_default()) else {
            continue;
        };
        let mut from = end - chrono::TimeDelta::seconds(event["duration_s"].as_i64().unwrap_or(0));
        let inside: Vec<Moment> = moments
            .iter()
            .map(|(at, _)| *at)
            .filter(|at| *at > from && *at < end)
            .collect();
        for until in inside.into_iter().chain([end]) {
            *spent.entry(task_at(moments, Some(from))).or_insert(0) += (until - from).num_seconds();
            from = until;
        }
    }
    spent
}

fn add(total: &mut Option<Usage>, more: &Usage) {
    let held = total.get_or_insert_with(Usage::default);
    held.input += more.input;
    held.output += more.output;
    held.cache_read += more.cache_read;
    held.cache_write += more.cache_write;
}

fn add_cost(total: &mut Option<f64>, more: Option<f64>) {
    if let Some(more) = more {
        *total = Some(total.unwrap_or(0.0) + more);
    }
}

/// The report on `days` of one project, or on one task of it.
pub fn report(
    project: &Project,
    days: i64,
    only: &str,
    prices: Option<&Pricing>,
) -> Result<Report> {
    let cfg = config::load_engineer()?;
    let since = util::now() - util::time_delta(days.saturating_mul(86_400))?;
    let since_text = util::iso(since);
    // Newest last. What a session had in hand may have been taken up before the window.
    let events: Vec<Value> = journal::tail(
        usize::MAX,
        &["delegate", "drive.pass", "turn", "task.new", "task.state"],
        &project.id(),
    );
    let sessions = sessions(project, &since_text);
    let mut rows: BTreeMap<(String, bool, String), Row> = BTreeMap::new();
    let mut report = Report {
        days,
        ..Report::default()
    };
    let mut taken: HashSet<String> = HashSet::new();
    let mut seen: HashSet<String> = HashSet::new();
    let estimate = |model: &str, usage: &Usage| {
        Some(prices?.cost_micro(model, usage)? as f64 / ledger::MICRO as f64)
    };

    let runs: Vec<&Value> = events
        .iter()
        .filter(|event| matches!(event["kind"].as_str(), Some("delegate" | "drive.pass")))
        .filter(|event| event["ts"].as_str().unwrap_or_default() >= since_text.as_str())
        .collect();
    let mut discarded: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    for (at, event) in runs.iter().enumerate() {
        let text = |key: &str| event[key].as_str().unwrap_or_default();
        let output = evidence::locate(project, text("evidence"))
            .and_then(|folder| std::fs::read(folder.join("output.log")).ok());
        let told = output.and_then(|raw| from_output(&String::from_utf8_lossy(&raw)));
        let (mut usage, cost, by_output) = told.unwrap_or_default();
        let child = sessions.iter().find(|session| {
            (!session.run.is_empty() && session.run == text("run"))
                || (!by_output.is_empty() && session.name == by_output)
        });
        let mut whole = usage.is_some();
        if let Some(child) = child {
            taken.insert(child.name.clone());
            let calls = calls_of(project, child);
            if usage.is_none() {
                whole = calls.as_ref().is_some_and(|calls| {
                    !calls.is_empty() && calls.iter().all(|call| call.usage.is_some())
                });
            }
            // The tool's own total stands; its calls are only marked, so that no copy of them counts again.
            let mut read = None;
            for call in calls
                .into_iter()
                .flatten()
                .filter(|call| seen.insert(format!("{}:{}", call.tool, call.id)))
            {
                if let Some(more) = &call.usage {
                    add(&mut read, more);
                }
            }
            usage = usage.or(read);
        }
        if !only.is_empty() && text("task") != only {
            continue;
        }
        let gone = discarded
            .entry(text("task").to_string())
            .or_insert_with(|| {
                let decided = crate::decisions::list(text("task")).unwrap_or_default();
                decided
                    .into_iter()
                    .filter(|one| one.verdict == crate::decisions::DISCARD)
                    .map(|one| one.evidence)
                    .collect()
            });
        let again = !text("order").is_empty()
            && runs[at + 1..].iter().any(|later| {
                later["task"] == event["task"]
                    && later["role"] == event["role"]
                    && later["order"] == event["order"]
            });
        let redone = event["exit_code"].as_i64().unwrap_or(0) != 0
            || gone.contains(text("evidence"))
            || again;
        let tier = if text("tier").is_empty() {
            "other"
        } else {
            text("tier")
        };
        let row = rows
            .entry((text("task").to_string(), true, tier.to_string()))
            .or_default();
        row.runs += 1;
        row.redone += usize::from(redone);
        row.unknown += usize::from(!whole);
        row.models
            .extend((!text("model").is_empty()).then(|| text("model").to_string()));
        row.cost_unknown += usize::from(cost.is_none());
        add_cost(&mut row.cost_usd, cost);
        if let Some(usage) = &usage {
            add(&mut row.tokens, usage);
            if cost.is_none() {
                add_cost(&mut row.estimated_usd, estimate(text("model"), usage));
            }
        }
        if let Some(took) = event["duration_s"].as_f64() {
            *row.seconds.get_or_insert(0) += took.round() as i64;
        }
        report.sources += 1;
        report.known += usize::from(whole);
    }

    for session in sessions
        .iter()
        .filter(|session| !taken.contains(&session.name))
    {
        let moments = in_hand(session, &events);
        let spent: Vec<Value> = events
            .iter()
            .filter(|event| event["ts"].as_str().unwrap_or_default() >= since_text.as_str())
            .cloned()
            .collect();
        let mut spent = time_of(session, &spent, &moments);
        let Some(calls) = calls_of(project, session) else {
            // Turns were taken, or one is under way, and nothing says what they used.
            let mut worked: BTreeMap<String, Option<i64>> = spent
                .into_iter()
                .map(|(task, seconds)| (task, Some(seconds)))
                .collect();
            if !session.turn.is_empty() {
                worked
                    .entry(task_at(&moments, Some(util::now())))
                    .or_insert(None);
            }
            worked.retain(|task, _| only.is_empty() || task == only);
            for (task, seconds) in &worked {
                let row = rows
                    .entry((task.clone(), false, tier_of(&session.model, &cfg)))
                    .or_default();
                row.runs += 1;
                row.unknown += 1;
                row.cost_unknown += 1;
                if let Some(seconds) = seconds {
                    *row.seconds.get_or_insert(0) += seconds;
                }
            }
            report.sources += usize::from(!worked.is_empty());
            continue;
        };
        let mut touched: BTreeMap<(String, String), bool> = BTreeMap::new();
        let mut most: BTreeMap<String, (i64, String)> = BTreeMap::new();
        for call in calls {
            let at = util::parse_iso(&call.at).ok();
            if at.is_some_and(|at| at < since) || !seen.insert(format!("{}:{}", call.tool, call.id))
            {
                continue;
            }
            let task = task_at(&moments, at);
            if !only.is_empty() && task != only {
                continue;
            }
            let tier = tier_of(&call.model, &cfg);
            let row = rows.entry((task.clone(), false, tier.clone())).or_default();
            row.models.insert(call.model.clone());
            let whole = touched.entry((task.clone(), tier.clone())).or_insert(true);
            *whole &= call.usage.is_some();
            if let Some(usage) = &call.usage {
                add(&mut row.tokens, usage);
                add_cost(&mut row.estimated_usd, estimate(&call.model, usage));
                if !call.tools.is_empty()
                    && call
                        .tools
                        .iter()
                        .all(|tool| EXECUTION.contains(&tool.as_str()))
                {
                    row.execution += usage.output;
                }
                let busiest = most.entry(task).or_default();
                if usage.output >= busiest.0 {
                    *busiest = (usage.output, tier);
                }
            }
        }
        for ((task, tier), whole) in &touched {
            let row = rows
                .get_mut(&(task.clone(), false, tier.clone()))
                .expect("a call made it");
            row.runs += 1;
            row.unknown += usize::from(!whole);
            row.cost_unknown += 1;
        }
        // The time of a task goes to the tier that wrote most of it in this session.
        for (task, (_, tier)) in most {
            if let Some(seconds) = spent.remove(&task) {
                *rows
                    .get_mut(&(task, false, tier))
                    .expect("a call made it")
                    .seconds
                    .get_or_insert(0) += seconds;
            }
        }
        if !touched.is_empty() {
            report.sources += 1;
            report.known += usize::from(touched.values().all(|whole| *whole));
        }
    }

    report.rows = rows
        .into_iter()
        .map(|((task, delegated, tier), row)| Row {
            task,
            delegated,
            tier,
            ..row
        })
        .collect();
    report.coverage_percent =
        (report.sources > 0).then(|| (100 * report.known / report.sources) as i64);
    let output = |wanted: &dyn Fn(&Row) -> bool| -> i64 {
        report
            .rows
            .iter()
            .filter(|row| wanted(row))
            .filter_map(|row| row.tokens.as_ref())
            .map(|tokens| tokens.output)
            .sum()
    };
    let (all, flash) = (output(&|_| true), output(&|row| row.tier == "flash"));
    if all > 0
        && report
            .coverage_percent
            .is_some_and(|known| known >= COVERAGE)
    {
        report.flash_share_percent = Some((100.0 * flash as f64 / all as f64).round() as i64);
    }
    report.notes = notes(&report.rows);
    Ok(report)
}

/// Tasks whose editing and running stayed on the strong tier, when nothing says that they are hard.
fn notes(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .filter(|row| !row.delegated && row.tier == "flagship" && !row.task.is_empty())
        .filter(|row| !rows.iter().any(|other| other.delegated && other.task == row.task))
        .filter_map(|row| {
            let output = row.tokens.as_ref()?.output;
            if row.execution < WORTH_A_NOTE || row.execution * 2 < output {
                return None;
            }
            let task = tasks::load(&row.task).ok()?;
            matches!(task.layer.as_str(), "" | "task" | "module").then(|| {
                format!(
                    "{} ({}): {}% of what the flagship wrote went into edits and commands. If the steps were clear, \
                     `harness delegate coder` does that on the lighter tier.",
                    task.title,
                    task.id,
                    100 * row.execution / output.max(1)
                )
            })
        })
        .collect()
}

fn amount(tokens: i64) -> String {
    match tokens {
        ..=9_999 => tokens.to_string(),
        10_000..=999_999 => format!("{}k", (tokens + 500) / 1000),
        _ => format!("{:.1}M", tokens as f64 / 1e6),
    }
}

/// The one line on the share, for the report and for `harness retro`.
pub fn share_line(report: &Report) -> Option<String> {
    let coverage = report.coverage_percent?;
    let seen = format!(
        "tokens are known for {} of {} runs and sessions ({coverage}%)",
        report.known, report.sources
    );
    Some(match report.flash_share_percent {
        Some(share) => format!("flash wrote {share}% of the output, main sessions included; {seen}. The goal is 70–80%"),
        None => format!("no share of flash is given; {seen}"),
    })
}

pub fn render(report: &Report) -> Vec<String> {
    let mut lines = vec![format!(
        "Usage, last {} day(s): {}",
        report.days,
        share_line(report).unwrap_or_else(|| "no run and no session on record".to_string())
    )];
    let mut last = None;
    for row in &report.rows {
        if last != Some(&row.task) {
            let title = tasks::load(&row.task).map(|task| format!("{} ({})", task.title, task.id));
            lines.push(String::new());
            lines.push(if row.task.is_empty() {
                "No task in hand".to_string()
            } else {
                title.unwrap_or_else(|_| row.task.clone())
            });
            last = Some(&row.task);
        }
        let mut parts = vec![format!(
            "{} {}",
            row.runs,
            if row.delegated {
                "delegated run(s)"
            } else {
                "main session(s)"
            }
        )];
        parts.push(match &row.tokens {
            Some(tokens) => format!(
                "output {}, input {}, cache {} read and {} written",
                amount(tokens.output),
                amount(tokens.input),
                amount(tokens.cache_read),
                amount(tokens.cache_write)
            ),
            None => "tokens unknown".to_string(),
        });
        if row.unknown > 0 && row.tokens.is_some() {
            parts.push(format!("not all known for {}", row.unknown));
        }
        parts.push(match row.cost_usd {
            Some(cost) if row.cost_unknown == 0 => format!("${cost:.2}"),
            Some(cost) => format!("${cost:.2}, unknown for {}", row.cost_unknown),
            None => "cost unknown".to_string(),
        });
        if let Some(cost) = row.estimated_usd {
            parts.push(format!("about ${cost:.2} by the price list"));
        }
        parts.push(match row.seconds {
            Some(seconds) => util::time_delta(seconds)
                .map(util::human_delta)
                .unwrap_or_default(),
            None => "time unknown".to_string(),
        });
        if row.delegated {
            parts.push(format!("{} redone", row.redone));
        }
        let models: Vec<&str> = row
            .models
            .iter()
            .map(String::as_str)
            .filter(|model| !model.is_empty())
            .collect();
        lines.push(format!(
            "  {} ({}): {}",
            row.tier,
            if models.is_empty() {
                "model unknown".to_string()
            } else {
                models.join(", ")
            },
            parts.join("; ")
        ));
    }
    if !report.notes.is_empty() {
        lines.push(String::new());
        lines.extend(report.notes.iter().map(|note| format!("- {note}")));
    }
    lines
}
