//! The call chain of a request, as a table a program can check (M6).
//!
//! A change on a request path — the `[core]` paths of the project, and the paths it declares under
//! `[core] chain` — carries a `## Call chain` section in the handoff: one `Entry:` line with its time limit,
//! and a row for every call that leaves the process. The table is the agent's. The arithmetic is done here:
//! what is missing, what does not fit in the time there is, and which layers retry on top of each other,
//! each named by its hop. A hop no run has shown is marked inferred.
//!
//! Two things keep the chain honest end to end. A table whose hops hang off more than one caller is not one
//! request: the break is named, never summed over as if it were a second entry. And what nobody could follow
//! is carried in the table's own section, as `Not followed: <what> — <who knows>`; a reason nobody filled in
//! is a finding, so a reader is never shown a chain that quietly stops where the tool stopped looking.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use crate::tasks::Task;

/// The heading a handoff's call chain is written under.
pub const HEADING: &str = "## Call chain";
/// The Definition-of-Done item.
pub const ITEM: &str = "chain";
pub const TEXT: &str = "A change on a request path carries its call chain in the handoff";

pub const COLUMNS: [&str; 8] = [
    "hop",
    "from → to",
    "group",
    "strength",
    "timeout",
    "retries",
    "on failure",
    "basis",
];
/// The columns every hop has to fill: the group is only for hops made at the same time.
const NEEDED: std::ops::Range<usize> = 3..8;

/// A cell that holds a quantity: what it says, that there is none, or that nobody knows yet and who does.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Amount {
    Is(f64),
    None,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct Hop {
    cells: Vec<String>,
    from: String,
    to: String,
}

impl Hop {
    fn cell(&self, at: usize) -> &str {
        self.cells.get(at).map(String::as_str).unwrap_or("")
    }

    fn name(&self) -> String {
        if self.to.is_empty() {
            format!("hop {}", self.cell(0))
        } else {
            format!("hop {} ({} → {})", self.cell(0), self.from, self.to)
        }
    }

    fn timeout(&self) -> Option<Amount> {
        duration(self.cell(4))
    }

    fn retries(&self) -> Option<Amount> {
        let cell = self.cell(5);
        if is_none(cell) {
            return Some(Amount::Is(0.0));
        }
        if unknown(cell) {
            return Some(Amount::Unknown);
        }
        let digits: String = cell.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok().map(Amount::Is)
    }

    fn retries_now(&self) -> f64 {
        match self.retries() {
            Some(Amount::Is(times)) => times,
            _ => 0.0,
        }
    }

    /// The longest its caller can wait for it, every retry counted.
    fn longest(&self) -> Option<f64> {
        match self.timeout() {
            Some(Amount::Is(ms)) => Some(ms * (self.retries_now() + 1.0)),
            _ => None,
        }
    }
}

/// The prefix of a line that names what nobody followed: `Not followed: <what> — <who knows>`,
/// the reason after a dash.
const GAPS: [&str; 2] = ["not followed:", "未跟进:"];

/// Somewhere the chain stops because nobody could see further, and who can.
#[derive(Debug, Clone)]
struct Gap {
    what: String,
    reason: String,
}

/// One request: its entry, the time it has, and its hops.
#[derive(Debug, Clone)]
pub struct Chain {
    entry: String,
    limit: String,
    hops: Vec<Hop>,
    /// `No hops: <why>`: the request never leaves the process.
    stays: bool,
    /// What the chain does not reach into, and who knows what is there.
    gaps: Vec<Gap>,
}

/// What a handoff's call chains come to.
#[derive(Debug, Default, PartialEq)]
pub struct Verdict {
    /// Each names the hop it is about.
    pub findings: Vec<String>,
    pub hops: usize,
    /// The hops no run has shown.
    pub inferred: Vec<String>,
    /// What the chain says it does not reach into: what, and who knows.
    pub gaps: Vec<(String, String)>,
}

fn open(cell: &str) -> bool {
    let bare = cell
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    matches!(
        bare.as_str(),
        "" | "unknown" | "tbd" | "todo" | "未知" | "待定"
    )
}

/// `unknown: who knows, or how to find out`.
fn unknown(cell: &str) -> bool {
    let cell = cell.to_lowercase();
    !open(&cell) && (cell.starts_with("unknown") || cell.starts_with("未知"))
}

fn is_none(cell: &str) -> bool {
    matches!(
        cell.trim().to_lowercase().as_str(),
        "none" | "no" | "无" | "没有"
    )
}

/// Milliseconds. `None` when the text is no duration.
fn duration(cell: &str) -> Option<Amount> {
    static TIME: OnceLock<Regex> = OnceLock::new();
    if is_none(cell) {
        return Some(Amount::None);
    }
    if unknown(cell) {
        return Some(Amount::Unknown);
    }
    let time = TIME.get_or_init(|| {
        Regex::new(r"(?i)^(\d+(?:\.\d+)?)\s*(ms|s|sec|m|min|h|毫秒|秒|分钟|小时)\b")
            .expect("durations")
    });
    let found = time.captures(cell.trim())?;
    let unit = match found[2].to_lowercase().as_str() {
        "ms" | "毫秒" => 1.0,
        "s" | "sec" | "秒" => 1_000.0,
        "m" | "min" | "分钟" => 60_000.0,
        _ => 3_600_000.0,
    };
    Some(Amount::Is(found[1].parse::<f64>().ok()? * unit))
}

fn said(ms: f64) -> String {
    if ms >= 1_000.0 {
        format!("{} s", (ms / 10.0).round() / 100.0)
    } else {
        format!("{} ms", ms.round())
    }
}

/// The chains written under [`HEADING`], in every section of that name.
pub fn parse(text: &str) -> Vec<Chain> {
    static ENTRY: OnceLock<Regex> = OnceLock::new();
    let entry = ENTRY.get_or_init(|| {
        Regex::new(r"(?i)^entry:\s*(.*?)(?:[,;]\s*limit:?\s+(.+?))?\s*$").expect("entry lines")
    });
    let mut chains: Vec<Chain> = Vec::new();
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with("## ") {
            inside = line == HEADING;
            continue;
        }
        if !inside {
            continue;
        }
        if let Some(found) = entry.captures(line) {
            let part = |at: usize| {
                found
                    .get(at)
                    .map(|part| part.as_str().to_string())
                    .unwrap_or_default()
            };
            chains.push(Chain {
                entry: part(1),
                limit: part(2),
                hops: Vec::new(),
                stays: false,
                gaps: Vec::new(),
            });
            continue;
        }
        if line
            .to_lowercase()
            .strip_prefix("no hops:")
            .is_some_and(|why| !open(why))
        {
            if let Some(chain) = chains.last_mut() {
                chain.stays = true;
            }
            continue;
        }
        // `Not followed: <what> — <who knows>`: where the chain stops, carried in the table's own
        // section so that the next reader sees the hole and not a chain that looks whole.
        let lowered = line.to_lowercase();
        if let Some(rest) = GAPS.iter().find_map(|mark| {
            lowered
                .find(mark)
                .filter(|at| *at == 0)
                .map(|at| &line[at + mark.len()..])
        }) {
            // A dash and nothing else: `file.py:21` and `unknown: who` both hold colons.
            let (what, reason) = ["—", "--", "–"]
                .iter()
                .find_map(|mark| rest.split_once(mark))
                .unwrap_or((rest, ""));
            if let Some(chain) = chains.last_mut() {
                chain.gaps.push(Gap {
                    what: what.trim().trim_matches('`').to_string(),
                    reason: reason.trim().to_string(),
                });
            }
            continue;
        }
        let Some(inner) = line.strip_prefix('|') else {
            continue;
        };
        let inner = inner.strip_suffix('|').unwrap_or(inner);
        let cells: Vec<String> = inner
            .split('|')
            .map(|cell| cell.trim().trim_matches('`').to_string())
            .collect();
        let rule = cells
            .iter()
            .all(|cell| cell.chars().all(|c| matches!(c, '-' | ':')));
        if rule || cells[0].eq_ignore_ascii_case("hop") {
            continue;
        }
        let way = cells.get(1).cloned().unwrap_or_default();
        let (from, to) = way
            .split_once('→')
            .or_else(|| way.split_once("->"))
            .unwrap_or((&way, ""));
        let hop = Hop {
            from: from.trim().to_string(),
            to: to.trim().to_string(),
            cells,
        };
        if chains.is_empty() {
            chains.push(Chain {
                entry: String::new(),
                limit: String::new(),
                hops: Vec::new(),
                stays: false,
                gaps: Vec::new(),
            });
        }
        chains.last_mut().expect("a chain").hops.push(hop);
    }
    chains
}

impl Chain {
    /// The hops `from` makes, the ones made at the same time together, in the order they are written.
    fn made_by(&self, from: &str) -> Vec<Vec<&Hop>> {
        let mut out: Vec<Vec<&Hop>> = Vec::new();
        for hop in self.hops.iter().filter(|hop| hop.from == from) {
            let group = hop.cell(2);
            match out
                .iter_mut()
                .find(|others| !group.is_empty() && others[0].cell(2) == group)
            {
                Some(others) => others.push(hop),
                None => out.push(vec![hop]),
            }
        }
        out
    }

    /// The longest `from` can be busy with its own calls, and the hops that make it so.
    fn busy(&self, from: &str) -> (f64, Vec<&Hop>) {
        let slowest = self.made_by(from).into_iter().filter_map(|group| {
            group
                .into_iter()
                .filter_map(|hop| Some((hop.longest()?, hop)))
                .max_by(|a, b| a.0.total_cmp(&b.0))
        });
        slowest.fold((0.0, Vec::new()), |(sum, mut hops), (longest, hop)| {
            hops.push(hop);
            (sum + longest, hops)
        })
    }

    /// Where the request comes in: what calls and is called by nobody.
    fn starts(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for hop in &self.hops {
            if !out.contains(&hop.from.as_str())
                && !self.hops.iter().any(|other| other.to == hop.from)
            {
                out.push(&hop.from);
            }
        }
        if out.is_empty() {
            out.extend(self.hops.first().map(|hop| hop.from.as_str()));
        }
        out
    }

    /// A request has one place it starts. Hops that hang off a second one are another chain, or a hop
    /// nobody wrote: either way the table is not the request, and the time of the two is not one sum.
    fn whole(&self) -> Vec<String> {
        let starts = self.starts();
        if starts.len() < 2 {
            return Vec::new();
        }
        let named: Vec<String> = starts
            .iter()
            .skip(1)
            .map(|start| {
                let first = self
                    .hops
                    .iter()
                    .find(|hop| &hop.from == start)
                    .map(Hop::name)
                    .unwrap_or_default();
                format!("`{start}` ({first})")
            })
            .collect();
        vec![format!(
            "the chain breaks: `{}` starts the request, and nothing reaches {}. Add the hop that reaches {}, \
             or give it an `Entry:` line of its own",
            starts[0],
            named.join(", "),
            if named.len() == 1 { "it" } else { "each" },
        )]
    }

    fn time(&self) -> Vec<String> {
        let sum = |hops: &[&Hop]| {
            hops.iter()
                .map(|hop| match (hop.timeout(), hop.retries_now()) {
                    (Some(Amount::Is(ms)), times) if times > 0.0 => {
                        format!("{} takes {} × {}", hop.name(), said(ms), times + 1.0)
                    }
                    (Some(Amount::Is(ms)), _) => format!("{} takes {}", hop.name(), said(ms)),
                    _ => hop.name(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut out = Vec::new();
        if let Some(Amount::Is(limit)) = duration(&self.limit) {
            let parts: Vec<(f64, Vec<&Hop>)> = self
                .starts()
                .into_iter()
                .map(|start| self.busy(start))
                .collect();
            let total: f64 = parts.iter().map(|part| part.0).sum();
            let hops: Vec<&Hop> = parts.into_iter().flat_map(|part| part.1).collect();
            if total > limit {
                out.push(format!(
                    "{} does not fit in the {} of `{}`: {}",
                    said(total),
                    said(limit),
                    self.entry,
                    sum(&hops)
                ));
            }
        }
        // One level down it is the same mistake: the caller gives up and the callee goes on working.
        for hop in &self.hops {
            let Some(Amount::Is(waits)) = hop.timeout() else {
                continue;
            };
            let (total, hops) = self.busy(&hop.to);
            if total > waits {
                out.push(format!(
                    "{} is given up after {}, and what {} calls can take {}: {}",
                    hop.name(),
                    said(waits),
                    hop.to,
                    said(total),
                    sum(&hops)
                ));
            }
        }
        out
    }

    /// Hops that retry on one way through the chain: the tries multiply.
    fn retried(&self) -> Vec<String> {
        fn walk<'a>(
            chain: &'a Chain,
            way: &mut Vec<&'a Hop>,
            found: &mut Vec<Vec<&'a Hop>>,
            steps: &mut usize,
        ) {
            *steps += 1;
            let last = way[way.len() - 1];
            let next: Vec<&Hop> = chain
                .hops
                .iter()
                .filter(|hop| {
                    hop.from == last.to && !way.iter().any(|seen| std::ptr::eq(*seen, *hop))
                })
                .collect();
            if next.is_empty() || *steps > 2_000 {
                found.push(
                    way.iter()
                        .copied()
                        .filter(|hop| hop.retries_now() > 0.0)
                        .collect(),
                );
                return;
            }
            for hop in next {
                way.push(hop);
                walk(chain, way, found, steps);
                way.pop();
            }
        }
        let mut found = Vec::new();
        let starts = self.starts();
        for hop in self
            .hops
            .iter()
            .filter(|hop| starts.contains(&hop.from.as_str()))
        {
            walk(self, &mut vec![hop], &mut found, &mut 0);
        }
        let mut said = BTreeSet::new();
        for hops in found.into_iter().filter(|hops| hops.len() > 1) {
            let times: f64 = hops.iter().map(|hop| hop.retries_now() + 1.0).product();
            said.insert(format!(
                "retries multiply: {} each retry, so one request can reach {} {} times. Retry in one layer",
                hops.iter().map(|hop| hop.name()).collect::<Vec<_>>().join(", "),
                hops[hops.len() - 1].to,
                times
            ));
        }
        said.into_iter().collect()
    }

    fn cells(&self) -> Vec<String> {
        let mut out = Vec::new();
        for hop in &self.hops {
            let mut missing: Vec<&str> = NEEDED
                .filter(|at| open(hop.cell(*at)))
                .map(|at| COLUMNS[at])
                .collect();
            if hop.from.is_empty() || hop.to.is_empty() {
                missing.insert(0, COLUMNS[1]);
            }
            if !missing.is_empty() {
                out.push(format!(
                    "{} does not say: {}",
                    hop.name(),
                    missing.join(", ")
                ));
            }
            let strength = hop.cell(3).to_lowercase();
            if !open(&strength)
                && !unknown(&strength)
                && !matches!(strength.as_str(), "strong" | "weak" | "强" | "弱")
            {
                out.push(format!(
                    "{}: strength is `strong` or `weak`, not `{}`",
                    hop.name(),
                    hop.cell(3)
                ));
            }
            match hop.timeout() {
                Some(Amount::None) => out.push(format!(
                    "{} has no timeout: it can hold the request for ever",
                    hop.name()
                )),
                None if !open(hop.cell(4)) => out.push(format!(
                    "{}: `{}` is no timeout (`800 ms`, `2 s`)",
                    hop.name(),
                    hop.cell(4)
                )),
                _ => {}
            }
            if hop.retries().is_none() && !open(hop.cell(5)) {
                out.push(format!(
                    "{}: `{}` is no number of retries",
                    hop.name(),
                    hop.cell(5)
                ));
            }
        }
        out
    }

    fn check(&self, basis: &dyn Fn(&str) -> Result<bool, String>, out: &mut Verdict) {
        if self.entry.is_empty() || duration(&self.limit).is_none() {
            out.findings.push(format!(
                "`{}` states no limit: write `Entry: <the request>, limit 3 s` above its table (`limit none` for a job nobody waits for)",
                if self.entry.is_empty() { "Entry:" } else { &self.entry }
            ));
        }
        if self.hops.is_empty() && !self.stays {
            out.findings.push(format!(
                "`{}` has no hops. When it never leaves the process, write `No hops: <why>`",
                self.entry
            ));
        }
        out.findings.extend(self.cells());
        out.findings.extend(self.whole());
        out.findings.extend(self.time());
        out.findings.extend(self.retried());
        for gap in &self.gaps {
            if open(&gap.reason) {
                out.findings.push(format!(
                    "`{}` is not followed and the line does not say who knows: write \
                     `Not followed: {} — unknown: <who knows>`, or the hop itself as a row",
                    gap.what, gap.what
                ));
            }
            out.gaps.push((gap.what.clone(), gap.reason.clone()));
        }
        out.hops += self.hops.len();
        for hop in &self.hops {
            if open(hop.cell(7)) {
                continue;
            }
            match basis(hop.cell(7)) {
                Ok(true) => {}
                Ok(false) => out.inferred.push(hop.cell(0).to_string()),
                Err(why) => out.findings.push(format!("{}: {why}", hop.name())),
            }
        }
    }

    fn draw(&self, basis: &dyn Fn(&str) -> Result<bool, String>) -> String {
        fn below(
            chain: &Chain,
            from: &str,
            depth: usize,
            seen: &mut Vec<String>,
            basis: &dyn Fn(&str) -> Result<bool, String>,
            out: &mut String,
        ) {
            for group in chain.made_by(from) {
                for hop in &group {
                    let tries = hop.retries_now() + 1.0;
                    let mut facts = vec![hop.cell(3).to_string(), hop.cell(4).to_string()];
                    if tries > 1.0 {
                        facts.push(format!("up to {tries} tries"));
                    }
                    if group.len() > 1 {
                        facts.push(format!(
                            "at the same time as the others of `{}`",
                            hop.cell(2)
                        ));
                    }
                    facts.push(match basis(hop.cell(7)) {
                        Ok(true) => format!("seen: {}", hop.cell(7)),
                        _ => format!("inferred: {}", hop.cell(7)),
                    });
                    facts.retain(|fact| !fact.is_empty());
                    out.push_str(&format!(
                        "{}→ {}  [{}]\n",
                        "  ".repeat(depth),
                        hop.to,
                        facts.join("; ")
                    ));
                    if seen.contains(&hop.to) {
                        continue;
                    }
                    seen.push(hop.to.clone());
                    below(chain, &hop.to, depth + 1, seen, basis, out);
                }
            }
        }
        let limit = if self.limit.is_empty() {
            "not stated"
        } else {
            &self.limit
        };
        let mut out = format!("{} (limit {limit})\n", self.entry);
        for start in self.starts() {
            out.push_str(&format!("  {start}\n"));
            below(
                self,
                start,
                2,
                &mut vec![start.to_string()],
                basis,
                &mut out,
            );
        }
        for gap in &self.gaps {
            let reason = if open(&gap.reason) {
                "nobody is named".to_string()
            } else {
                gap.reason.clone()
            };
            out.push_str(&format!("  ? {}  [not followed: {reason}]\n", gap.what));
        }
        out
    }
}

/// Judge the chains of `text`. `basis` says whether what a hop cites shows it (`true`), only suggests it
/// (`false`), or does not exist.
pub fn check(chains: &[Chain], basis: &dyn Fn(&str) -> Result<bool, String>) -> Verdict {
    let mut out = Verdict::default();
    for chain in chains {
        chain.check(basis, &mut out);
    }
    out
}

/// What a hop cites: a run of this task that passed shows it; a place in the code suggests it.
fn basis_of(task: &Task, cell: &str) -> Result<bool, String> {
    static PLACE: OnceLock<Regex> = OnceLock::new();
    if let Some(seen) = crate::claims::observed(cell, task) {
        return seen;
    }
    if unknown(cell) {
        return Ok(false);
    }
    let place = PLACE.get_or_init(|| Regex::new(r"[\w@.\-/]*[\w\-]\.\w+").expect("places"));
    let named: Vec<&str> = place.find_iter(cell).map(|found| found.as_str()).collect();
    let there = |file: &str| {
        crate::claims::projects(task)
            .iter()
            .any(|project| project.root.join(file).is_file())
    };
    match named.as_slice() {
        [] => Err(format!("`{cell}` names neither a run (E-…) nor a file")),
        files if files.iter().any(|file| there(file)) => Ok(false),
        files => Err(format!("{} is not there", files[0])),
    }
}

fn chains(task: &Task) -> Vec<Chain> {
    parse(&std::fs::read_to_string(crate::handoff::path_for(task)).unwrap_or_default())
}

/// The verdict on the call chain of a task that changed `files` on a request path: status and detail.
pub fn judge(task: &Task, files: &[String]) -> (&'static str, String) {
    let chains = chains(task);
    let touched = match files {
        [] => String::new(),
        [one] => one.clone(),
        [first, rest @ ..] => format!("{first} and {} more", rest.len()),
    };
    if chains.is_empty() {
        return (
            "fail",
            format!(
                "{touched} is on a request path of this project (`[core] path` or `[core] chain`). Add `{HEADING}` to the handoff: \
                 `Entry: <the request>, limit 3 s`, then `| {} |` with a row for every call that leaves the process \
                 (`harness playbook call-chain`)",
                COLUMNS.join(" | ")
            ),
        );
    }
    let verdict = check(&chains, &|cell| basis_of(task, cell));
    if !verdict.findings.is_empty() {
        let shown: Vec<&str> = verdict
            .findings
            .iter()
            .take(6)
            .map(String::as_str)
            .collect();
        let more = verdict.findings.len() - shown.len();
        let rest = if more > 0 {
            format!("; and {more} more (`harness chain`)")
        } else {
            String::new()
        };
        return ("fail", format!("{}{rest}", shown.join("; ")));
    }
    let inferred = match verdict.inferred.len() {
        0 => String::new(),
        _ => format!(
            "; inferred, no run shows them: {}",
            verdict.inferred.join(", ")
        ),
    };
    // A chain that stops somewhere says so on the line that passes it, so the hole travels with the verdict.
    let gaps = match verdict.gaps.len() {
        0 => String::new(),
        _ => format!(
            "; not followed: {}",
            verdict
                .gaps
                .iter()
                .map(|(what, who)| format!("{what} ({who})"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    (
        "pass",
        format!("{} hop(s) for {touched}{inferred}{gaps}", verdict.hops),
    )
}

/// `harness chain`: the graph of the handoff's table, and what is wrong with it. `None` without a table.
pub fn render(task: &Task) -> Option<(String, bool)> {
    let chains = chains(task);
    if chains.is_empty() {
        return None;
    }
    let basis = |cell: &str| basis_of(task, cell);
    let mut out: String = chains
        .iter()
        .map(|chain| chain.draw(&basis))
        .collect::<Vec<_>>()
        .join("\n");
    let verdict = check(&chains, &basis);
    if !verdict.findings.is_empty() {
        out.push_str("\nWrong or missing:\n");
        for finding in &verdict.findings {
            out.push_str(&format!("- {finding}\n"));
        }
    }
    Some((out.trim_end().to_string(), verdict.findings.is_empty()))
}

/// What the code says about a dependency: whether a failure of it ends the request. The criterion is
/// written in one place so the draft and the comparison answer it the same way.
///
/// **Weak** is decidable, not a judgement: somewhere on the way from the entry to the call, the code
/// catches a failure of it and goes on — a `try` whose handler does not raise again, or
/// `with suppress(…)`. **Strong** is the absence of that: nothing on the way answers the failure, so it
/// becomes the request's. A guard at the caller counts, which is why strength belongs to the way through
/// the code and not to the call on its own.
///
/// There is a third answer, and giving it is the point. A handler that names only the project's own
/// error class catches a failure the code raised itself; whether the hop's own failure ever reaches it
/// is not readable from the text. That hop is neither weak nor strong here: the cell says `unknown`
/// and names the handler, for a person to settle.
fn strength(call: &crate::chain_python::Call) -> String {
    match &call.weak {
        Some(guard) if guard.catches => "weak".to_string(),
        Some(guard) => format!(
            "unknown: `{}` at {}:{} catches only what it names",
            guard.handler, guard.file, guard.line
        ),
        None => "strong".to_string(),
    }
}

/// `harness chain --from <file.py>:<function>`: the table as far as the code shows it.
pub fn draft(root: &Path, from: &str) -> crate::util::Result<String> {
    let (found, function) = read_code(root, from)?;
    let service = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "service".to_string());
    let mut out = format!(
        "A draft, read from the code; no request was seen. Check it, fill the empty cells and put it in the handoff.\n\
         Strength is read from the code: `weak` where something on the way catches a failure of the hop and goes on, \
         `strong` where nothing does.\n\n\
         {HEADING}\n\nEntry: {function}, limit <how long the caller waits>\n\n| {} |\n|{}\n",
        COLUMNS.join(" | "),
        "---|".repeat(COLUMNS.len())
    );
    for (at, call) in found.calls.iter().enumerate() {
        out.push_str(&format!(
            "| {} | {service} → {} | | {} | {} | unknown: not visible at the call | | {}:{}{} |\n",
            at + 1,
            call.to,
            strength(call),
            call.timeout,
            call.file,
            call.line,
            if call.guessed {
                " (reached by a method's name alone)"
            } else {
                ""
            }
        ));
    }
    if found.calls.is_empty() {
        out.push_str("\nNo call that leaves the process was recognized.\n");
    }
    let weak: Vec<String> = found
        .calls
        .iter()
        .enumerate()
        .filter_map(|(at, call)| {
            call.weak
                .as_ref()
                .filter(|guard| guard.catches)
                .map(|guard| {
                    format!(
                        "- hop {}: `{}` at {}:{}",
                        at + 1,
                        guard.handler,
                        guard.file,
                        guard.line
                    )
                })
        })
        .collect();
    if !weak.is_empty() {
        out.push_str("\nWeak because the code answers their failure, and the request goes on:\n");
        out.push_str(&format!("{}\n", weak.join("\n")));
    }
    // What the reader could not follow goes into the section in the form the gate reads, so that
    // copying the table into the handoff carries the holes with it instead of losing them.
    if !found.unknown.is_empty() {
        out.push_str("\nNot followed. Each may be a hop; say who knows, or write it as a row:\n");
        for call in &found.unknown {
            out.push_str(&format!(
                "Not followed: {} ({}:{}) — unknown: <who knows>\n",
                call.to, call.file, call.line
            ));
        }
    }
    Ok(out.trim_end().to_string())
}

fn read_code(root: &Path, from: &str) -> crate::util::Result<(crate::chain_python::Found, String)> {
    let Some((file, function)) = from
        .rsplit_once(':')
        .filter(|(file, name)| file.ends_with(".py") && !name.is_empty())
    else {
        crate::bail!("`<file.py>:<function>` is what this takes: only Python can be read so far. For another language write the table by hand (`harness playbook call-chain`)");
    };
    Ok((
        crate::chain_python::follow(root, file, function)?,
        function.to_string(),
    ))
}

/// `harness chain --against <file.py>:<function>`: what the code says that the handoff's table does not.
/// The table stays the agent's; this says where the two disagree, each disagreement naming its place in
/// the code, so that "strong" and "weak" are answerable and a hop nobody wrote is not silence.
pub fn against(task: &Task, root: &Path, from: &str) -> crate::util::Result<(String, bool)> {
    let (found, function) = read_code(root, from)?;
    let chains = chains(task);
    if chains.is_empty() {
        crate::bail!("the handoff of {} has no `{HEADING}`. `harness chain --from {from}` drafts one from the code", task.id);
    }
    let out = disagreements(&chains, &found, &function);
    let right = out.is_empty();
    let head = format!(
        "{} call(s) that leave the process and {} place(s) nobody could follow, read from `{from}`.",
        found.calls.len(),
        found.unknown.len()
    );
    let body = if right {
        "The table does not disagree with the code.".to_string()
    } else {
        format!(
            "The code and the table disagree:\n{}",
            out.iter()
                .map(|line| format!("- {line}"))
                .collect::<Vec<_>>()
                .join("\n")
        )
    };
    Ok((format!("{head}\n\n{body}"), right))
}

/// Where the written table and the code do not say the same thing: a hop only the code has, a
/// strength the code contradicts, a place nobody could follow that the table does not carry.
fn disagreements(
    chains: &[Chain],
    found: &crate::chain_python::Found,
    function: &str,
) -> Vec<String> {
    let hops: Vec<&Hop> = chains.iter().flat_map(|chain| chain.hops.iter()).collect();
    // A row is about a call when the row's callee names what the code reaches, or the other way round.
    let row = |to: &str| {
        hops.iter().find(|hop| {
            let (hop_to, to) = (hop.to.to_lowercase(), to.to_lowercase());
            !hop_to.is_empty() && (hop_to.contains(&to) || to.contains(&hop_to))
        })
    };
    let mut out = Vec::new();
    for call in &found.calls {
        match row(&call.to) {
            None => out.push(format!(
                "{} ({}:{}) is in the code and in no row of the table",
                call.to, call.file, call.line
            )),
            Some(hop) => {
                let said = hop.cell(3).to_lowercase();
                let said = match said.as_str() {
                    "强" => "strong".to_string(),
                    "弱" => "weak".to_string(),
                    other => other.to_string(),
                };
                // Only where the code answers: a guard that may not catch this failure settles nothing.
                match (said.as_str(), call.weak.as_ref().filter(|guard| guard.catches)) {
                    ("strong", Some(guard)) => out.push(format!(
                        "{} says strong, and `{}` at {}:{} answers its failure: the request goes on without it",
                        hop.name(), guard.handler, guard.file, guard.line
                    )),
                    ("weak", None) if call.weak.is_none() => out.push(format!(
                        "{} says weak, and nothing on the way from `{function}` catches its failure ({}:{}): say where the request goes on without it",
                        hop.name(), call.file, call.line
                    )),
                    _ => {}
                }
            }
        }
    }
    let carried: Vec<(String, String)> = chains
        .iter()
        .flat_map(|chain| {
            chain
                .gaps
                .iter()
                .map(|gap| (gap.what.clone(), gap.reason.clone()))
        })
        .collect();
    for call in &found.unknown {
        if !carried
            .iter()
            .any(|(what, _)| what.contains(&call.to) || call.to.contains(what.as_str()))
        {
            out.push(format!(
                "{} ({}:{}) could not be followed, and the table does not carry it: write `Not followed: {} — unknown: <who knows>`",
                call.to, call.file, call.line, call.to
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(limit: &str, rows: &[&str]) -> Verdict {
        let text = format!("# T\n\n{HEADING}\n\nEntry: POST /orders, limit {limit}\n\n| hop | from → to | group | strength | timeout | retries | on failure | basis |\n|---|---|---|---|---|---|---|---|\n{}\n\n## Next\n| 9 | x → y |\n", rows.join("\n"));
        check(&parse(&text), &|cell| {
            if cell.starts_with("E-") {
                Ok(true)
            } else {
                Ok(false)
            }
        })
    }

    #[test]
    fn an_empty_cell_names_its_hop() {
        let found = verdict(
            "3 s",
            &[
                "| 1 | api → pricing | | strong | 800 ms | 1 | fail with a price error | E-1 |",
                "| 2 | api → loyalty | | weak | 200 ms | 0 | | src/order.go |",
                "| 3 | api → audit | | weak | none | 0 | drop it | src/order.go |",
                "| 4 | api → tax | | weak | soon | often | unknown: ask finance | src/order.go |",
                "| 5 | api → mail | | medium | unknown: team mail | 0 |",
            ],
        );
        assert_eq!(
            found.findings,
            [
                "hop 2 (api → loyalty) does not say: on failure",
                "hop 3 (api → audit) has no timeout: it can hold the request for ever",
                "hop 4 (api → tax): `soon` is no timeout (`800 ms`, `2 s`)",
                "hop 4 (api → tax): `often` is no number of retries",
                "hop 5 (api → mail) does not say: on failure, basis",
                "hop 5 (api → mail): strength is `strong` or `weak`, not `medium`",
            ]
        );
        assert_eq!(
            (found.hops, found.inferred),
            (5, vec!["2".to_string(), "3".into(), "4".into()])
        );
    }

    #[test]
    fn hops_one_after_another_add_up_and_hops_at_the_same_time_do_not() {
        let row = |hop: u8, group: &str, retries: u8| {
            format!("| {hop} | api → s{hop} | {group} | strong | 2 s | {retries} | fail | E-1 |")
        };
        let three = [row(1, "", 0), row(2, "", 1), row(3, "", 0)];
        let found = verdict("5 s", &three.iter().map(String::as_str).collect::<Vec<_>>()).findings;
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].starts_with("8 s does not fit in the 5 s of `POST /orders`")
                && found[0].contains("hop 2 (api → s2) takes 2 s × 2"),
            "{found:?}"
        );
        assert!(
            verdict("8 s", &three.iter().map(String::as_str).collect::<Vec<_>>())
                .findings
                .is_empty()
        );
        assert!(verdict(
            "none",
            &three.iter().map(String::as_str).collect::<Vec<_>>()
        )
        .findings
        .is_empty());
        let two = [row(1, "a", 0), row(2, "a", 0)];
        assert!(
            verdict("3 s", &two.iter().map(String::as_str).collect::<Vec<_>>())
                .findings
                .is_empty()
        );
    }

    #[test]
    fn a_caller_that_gives_up_before_its_callee_is_done_is_named() {
        let found = verdict(
            "3 s",
            &[
                "| 1 | api → stock | | strong | 1 s | 0 | fail | E-1 |",
                "| 2 | stock -> db | | strong | 900 ms | 1 | fail | E-1 |",
            ],
        )
        .findings;
        assert_eq!(found, ["hop 1 (api → stock) is given up after 1 s, and what stock calls can take 1.8 s: hop 2 (stock → db) takes 900 ms × 2"]);
    }

    #[test]
    fn retries_in_layers_multiply_and_beside_each_other_do_not() {
        let found = verdict(
            "100 s",
            &[
                "| 1 | client → gateway | | strong | 50 s | 3 | fail | E-1 |",
                "| 2 | gateway → service | | strong | 10 s | 3 | fail | E-1 |",
                "| 3 | service → db | | strong | 1 s | 3 | fail | E-1 |",
            ],
        )
        .findings;
        let retries: Vec<&String> = found
            .iter()
            .filter(|found| found.starts_with("retries"))
            .collect();
        assert_eq!(retries.len(), 1, "{found:?}");
        for hop in [
            "hop 1 (client → gateway)",
            "hop 2 (gateway → service)",
            "hop 3 (service → db)",
            "reach db 64 times",
        ] {
            assert!(retries[0].contains(hop), "{retries:?}");
        }
        // Two calls of one caller; and a chain that comes back on itself ends.
        assert!(verdict(
            "9 s",
            &[
                "| 1 | api → a | | strong | 1 s | 1 | fail | E-1 |",
                "| 2 | api → b | | strong | 1 s | 1 | fail | E-1 |",
                "| 3 | b → c | | strong | 10 ms | 0 | fail | E-1 |",
            ]
        )
        .findings
        .is_empty());
        let back = verdict(
            "9 s",
            &[
                "| 1 | a → b | | strong | 1 s | 0 | fail | E-1 |",
                "| 2 | b → a | | strong | 1 s | 0 | fail | E-1 |",
            ],
        );
        assert_eq!(back.hops, 2);
    }

    #[test]
    fn an_entry_needs_a_limit_and_a_request_may_stay_inside() {
        assert!(parse("## Call chain\n\n_nothing yet_\n").is_empty());
        let none = check(&parse("## Call chain\nEntry: GET /health\n"), &|_| Ok(true)).findings;
        assert!(
            none.len() == 2
                && none[0].contains("states no limit")
                && none[1].contains("has no hops"),
            "{none:?}"
        );
        assert_eq!(
            check(
                &parse(
                    "## Call chain\nEntry: GET /health, limit 1 s\nNo hops: it reads a constant\n"
                ),
                &|_| Ok(true)
            ),
            Verdict::default()
        );
    }

    #[test]
    fn a_table_that_hangs_off_two_callers_is_not_one_request() {
        let found = verdict(
            "9 s",
            &[
                "| 1 | api → pricing | | strong | 1 s | 0 | fail | E-1 |",
                "| 2 | billing → ledger | | strong | 1 s | 0 | fail | E-1 |",
            ],
        )
        .findings;
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].starts_with("the chain breaks: `api` starts the request, and nothing reaches `billing` (hop 2 (billing → ledger))"),
            "{found:?}"
        );
        // The hop that joins them makes it one request again.
        assert!(verdict(
            "9 s",
            &[
                "| 1 | api → pricing | | strong | 1 s | 0 | fail | E-1 |",
                "| 2 | api → billing | | strong | 1 s | 0 | fail | E-1 |",
                "| 3 | billing → ledger | | strong | 1 s | 0 | fail | E-1 |",
            ]
        )
        .findings
        .is_empty());
    }

    #[test]
    fn where_the_chain_stops_is_carried_in_the_table_and_named() {
        let of = |line: &str| {
            let text = format!("{HEADING}\nEntry: POST /orders, limit 3 s\n| 1 | api → pricing | | strong | 1 s | 0 | fail | E-1 |\n{line}\n");
            let chains = parse(&text);
            (check(&chains, &|_| Ok(true)), chains)
        };
        // Nobody named: the hole is a finding, not a silence.
        let (bare, _) = of("Not followed: notify.send (shop/orders.py:21)");
        assert_eq!(bare.findings.len(), 1, "{:?}", bare.findings);
        assert!(bare.findings[0].starts_with("`notify.send (shop/orders.py:21)` is not followed and the line does not say who knows"), "{:?}", bare.findings);
        // Somebody named: it passes, and it travels with the verdict and the graph.
        let (told, chains) = of("Not followed: notify.send — unknown: ask the notifications team");
        assert!(told.findings.is_empty(), "{:?}", told.findings);
        assert_eq!(
            told.gaps,
            [(
                "notify.send".to_string(),
                "unknown: ask the notifications team".to_string()
            )]
        );
        assert!(chains[0]
            .draw(&|_| Ok(true))
            .contains("? notify.send  [not followed: unknown: ask the notifications team]"));
    }

    #[test]
    fn the_code_contradicts_a_strength_the_table_states() {
        use crate::chain_python::{Call, Found, Guard};
        let call = |to: &str, weak: Option<&str>| Call {
            to: to.to_string(),
            timeout: "1 s".to_string(),
            file: "shop/orders.py".to_string(),
            line: 7,
            guessed: false,
            weak: weak.map(|handler| Guard {
                handler: handler.to_string(),
                file: "shop/orders.py".to_string(),
                line: 11,
                catches: true,
            }),
        };
        let table = format!(
            "{HEADING}\nEntry: POST /orders, limit 3 s\n             | 1 | api → pricing | | strong | 1 s | 0 | fail | E-1 |\n             | 2 | api → loyalty | | weak | 1 s | 0 | leave the points out | E-1 |\n"
        );
        let chains = parse(&table);
        // What the code says of each, against what the table says.
        let found = Found {
            calls: vec![
                call("pricing", Some("except TimeoutError:")),
                call("loyalty", None),
                call("stock", None),
            ],
            unknown: vec![call("notify.send", None)],
        };
        let said = disagreements(&chains, &found, "create_order");
        assert_eq!(said, [
            "hop 1 (api → pricing) says strong, and `except TimeoutError:` at shop/orders.py:11 answers its failure: the request goes on without it",
            "hop 2 (api → loyalty) says weak, and nothing on the way from `create_order` catches its failure (shop/orders.py:7): say where the request goes on without it",
            "stock (shop/orders.py:7) is in the code and in no row of the table",
            "notify.send (shop/orders.py:7) could not be followed, and the table does not carry it: write `Not followed: notify.send — unknown: <who knows>`",
        ]);
        // A table that agrees, and that carries the hole, disagrees with nothing.
        let agrees = parse(&format!(
            "{HEADING}\nEntry: POST /orders, limit 3 s\n             | 1 | api → pricing | | weak | 1 s | 0 | no price shown | E-1 |\n             | 2 | api → loyalty | | strong | 1 s | 0 | fail | E-1 |\n             | 3 | api → stock | | strong | 1 s | 0 | fail | E-1 |\n             Not followed: notify.send — unknown: ask the notifications team\n"
        ));
        assert!(disagreements(&agrees, &found, "create_order").is_empty());
    }

    #[test]
    fn the_table_is_drawn_as_a_graph() {
        let chains = parse("## Call chain\nEntry: POST /orders, limit 3 s\n| 1 | api → stock | a | strong | 1 s | 1 | fail | E-1 |\n| 2 | api → points | a | weak | 200 ms | 0 | leave out | a.go |\n| 3 | stock → db | | strong | 500 ms | 0 | fail | E-1 |\n");
        let drawn = chains[0].draw(&|cell| Ok(cell.starts_with("E-")));
        assert_eq!(drawn, "POST /orders (limit 3 s)\n  api\n    → stock  [strong; 1 s; up to 2 tries; at the same time as the others of `a`; seen: E-1]\n      → db  [strong; 500 ms; seen: E-1]\n    → points  [weak; 200 ms; at the same time as the others of `a`; inferred: a.go]\n");
    }
}
