//! What happened, on one clock (M7).
//!
//! `harness timeline` puts side by side what is already on record: commits, recorded runs, the journal, and
//! files of deploys, configuration changes or logs that somebody exported. It keeps nothing. Every row says
//! where it comes from, a track says from when to when it has data, and two rows whose clocks cannot tell
//! which came first are marked. It never names a cause: that is what a hypothesis is for.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chrono::{Datelike, TimeDelta};
use regex::Regex;
use serde_json::Value;

use crate::paths::Project;
use crate::util::{self, Moment, Result};

/// The tracks a reader expects. One that nothing was read for says so for the whole window.
const EXPECTED: [&str; 6] = ["code", "runs", "events", "deploy", "config", "logs"];
/// Journal events that say what another track shows better, or nothing about what happened.
const QUIET: [&str; 3] = ["evidence", "turn", "notify"];
/// More rows than this are not read by anybody.
const ROWS: usize = 500;
/// A track with this many rows is a stream: a long silence in it is a hole, not peace.
const STREAM: usize = 20;

#[derive(Debug, Clone)]
struct Entry {
    at: Moment,
    what: String,
    source: String,
}

#[derive(Debug, Clone, Default)]
pub struct Track {
    name: String,
    entries: Vec<Entry>,
    /// From when to when the record reaches; what lies outside is not known.
    reach: Option<(Moment, Moment)>,
    /// How far its clock may be off.
    skew: i64,
    /// Only some of its lines were asked for, so silence says nothing.
    filtered: bool,
    /// Said under the table.
    note: String,
}

/// What is asked for on the command line.
#[derive(Debug, Default)]
pub struct Asked {
    pub imports: Vec<String>,
    pub zones: Vec<String>,
    pub skews: Vec<String>,
    pub matches: Vec<String>,
}

/// A time that names its zone, or is given one. `Err` when it has none.
fn moment(
    text: &str,
    zone: Option<&str>,
) -> Option<std::result::Result<(Moment, usize, usize), ()>> {
    static TIME: OnceLock<Regex> = OnceLock::new();
    let time = TIME.get_or_init(|| {
        Regex::new(r"(\d{4}-\d{2}-\d{2})[T ](\d{2}:\d{2})(:\d{2})?(?:[.,]\d+)?[ ]?(Z\b|UTC\b|GMT\b|[+-](?:0\d|1[0-4]):?[0-5]\d\b)?").expect("times")
    });
    let found = time.captures(text)?;
    let all = found.get(0).expect("the match");
    let zone = match found.get(4).map(|zone| zone.as_str()).or(zone) {
        None => return Some(Err(())),
        Some("Z" | "UTC" | "GMT") => "+00:00".to_string(),
        Some(zone) if zone.len() == 5 && !zone.contains(':') => {
            format!("{}:{}", &zone[..3], &zone[3..])
        }
        Some(zone) => zone.to_string(),
    };
    let seconds = found.get(3).map_or(":00", |seconds| seconds.as_str());
    let at = util::parse_iso(&format!("{}T{}{}{}", &found[1], &found[2], seconds, zone)).ok()?;
    Some(Ok((at, all.start(), all.end())))
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn month(name: &str) -> Option<u32> {
    MONTHS
        .iter()
        .position(|known| *known == name)
        .map(|index| index as u32 + 1)
}

/// The time of an access log in the common or combined format of nginx and Apache: `[10/Jan/2027:09:41:00 +0800]`.
/// It always names its zone.
fn access_time(text: &str) -> Option<(Moment, usize, usize)> {
    static TIME: OnceLock<Regex> = OnceLock::new();
    let time = TIME.get_or_init(|| {
        Regex::new(
            r"\[(\d{2})/([A-Z][a-z]{2})/(\d{4}):(\d{2}:\d{2}:\d{2})(?:\.\d+)? ([+-]\d{2})(\d{2})\]",
        )
        .expect("access times")
    });
    let found = time.captures(text)?;
    let all = found.get(0).expect("the match");
    let iso = format!(
        "{}-{:02}-{}T{}{}:{}",
        &found[3],
        month(&found[2])?,
        &found[1],
        &found[4],
        &found[5],
        &found[6]
    );
    Some((util::parse_iso(&iso).ok()?, all.start(), all.end()))
}

/// The time at the head of a syslog line in the old BSD form (RFC 3164): `Jan 10 09:41:00`, perhaps after its
/// `<priority>`. It names neither zone nor year: the zone must be stated, and the year is the file's (`year`).
fn syslog_time(
    text: &str,
    zone: Option<&str>,
    year: Option<(i32, Moment)>,
) -> Option<std::result::Result<(Moment, usize, usize), ()>> {
    static TIME: OnceLock<Regex> = OnceLock::new();
    let time = TIME.get_or_init(|| {
        Regex::new(r"^(?:<\d{1,3}>)?([A-Z][a-z]{2}) ([ \d]\d) (\d{2}:\d{2}:\d{2})\b")
            .expect("syslog times")
    });
    let found = time.captures(text)?;
    let all = found.get(0).expect("the match");
    let (Some(zone), Some((year, written))) = (zone, year) else {
        return Some(Err(()));
    };
    let zone = normal_zone(zone)?;
    let at = |year: i32| {
        util::parse_iso(&format!(
            "{year}-{:02}-{:02}T{}{zone}",
            month(&found[1])?,
            found[2].trim().parse::<u32>().ok()?,
            &found[3]
        ))
        .ok()
    };
    // A line is never written after its file: in a file of early January, December is last year's.
    let at = at(year)
        .filter(|at| *at <= written + TimeDelta::days(1))
        .or_else(|| at(year - 1))?;
    Some(Ok((at, all.start(), all.end())))
}

/// `--since` and `--until`: a time with its zone, or how long ago.
pub fn bound(text: &str) -> Result<Moment> {
    match moment(text, None) {
        Some(Ok((at, ..))) => Ok(at),
        Some(Err(())) => crate::bail!(
            "{text} names no time zone: write `{text}Z`, or its offset such as `+08:00`"
        ),
        None => Ok(util::now() - util::parse_duration(text)?),
    }
}

/// `name=value` options, by name.
fn named(what: &str, pairs: &[String]) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for pair in pairs {
        let Some((name, value)) = pair
            .split_once('=')
            .filter(|(name, value)| !name.trim().is_empty() && !value.trim().is_empty())
        else {
            crate::bail!(
                "--{what} takes `<track>={}`, not `{pair}`",
                if what == "import" {
                    "<file>"
                } else {
                    "<value>"
                }
            );
        };
        if out
            .insert(name.trim().to_string(), value.trim().to_string())
            .is_some()
        {
            crate::bail!("--{what} names {name} twice");
        }
    }
    Ok(out)
}

/// A line of an exported file: when, and what it says. `None` when it holds no time. `year` is the year the file
/// was last written, and when, for a syslog line that has none.
fn line_of(
    line: &str,
    zone: Option<&str>,
    year: Option<(i32, Moment)>,
) -> Option<std::result::Result<(Moment, String), ()>> {
    if let Ok(Value::Object(held)) = serde_json::from_str::<Value>(line) {
        let time = [
            "ts",
            "time",
            "timestamp",
            "@timestamp",
            "at",
            "date",
            "created_at",
        ]
        .iter()
        .find_map(|key| held.get(*key).map(|value| (*key, value)))?;
        let at = match time.1 {
            // Seconds or milliseconds since 1970 are UTC by what they are.
            Value::Number(number) => {
                let number = number.as_f64()?;
                let seconds = if number > 1e11 {
                    number / 1000.0
                } else {
                    number
                };
                chrono::DateTime::from_timestamp(seconds as i64, 0)?
            }
            Value::String(text) => match moment(text, zone)? {
                Ok((at, ..)) => at,
                Err(()) => return Some(Err(())),
            },
            _ => return None,
        };
        let says = ["msg", "message", "event", "text", "title", "name"]
            .iter()
            .find_map(|key| held.get(*key)?.as_str().map(String::from));
        let rest = || {
            held.iter()
                .filter(|(key, _)| key.as_str() != time.0)
                .map(|(key, value)| {
                    format!(
                        "{key}={}",
                        value
                            .as_str()
                            .map_or_else(|| value.to_string(), String::from)
                    )
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        return Some(Ok((at, says.unwrap_or_else(rest))));
    }
    let found = match moment(line, zone) {
        Some(found) => found,
        None => match access_time(line) {
            Some(found) => Ok(found),
            None => syslog_time(line, zone, year)?,
        },
    };
    Some(match found {
        Ok((at, start, end)) => {
            let edge =
                |c: char| c.is_whitespace() || matches!(c, ',' | ';' | '|' | '[' | ']' | '"');
            // Quotes go only around a value that is all one quoted text; `"GET /" 502 "curl"` keeps them all.
            let trim = |piece: &str| {
                let cut = piece.trim_matches(|c: char| c != '"' && edge(c));
                match cut
                    .strip_prefix('"')
                    .and_then(|rest| rest.strip_suffix('"'))
                {
                    Some(inner) if !inner.contains('"') => inner.trim_matches(edge).to_string(),
                    _ => cut.to_string(),
                }
            };
            let says = format!("{} {}", trim(&line[..start]), trim(&line[end..]));
            Ok((at, says.trim().to_string()))
        }
        Err(()) => Err(()),
    })
}

fn import(name: &str, path: &str, zone: Option<&str>, only: Option<&Regex>) -> Result<Track> {
    let text =
        std::fs::read(path).map_err(|error| util::HarnessError::new(format!("{path}: {error}")))?;
    let text = String::from_utf8_lossy(&text);
    let mut track = Track {
        name: name.to_string(),
        filtered: only.is_some(),
        ..Default::default()
    };
    // Old syslog lines carry no year: the year the file was last written stands for it, in the stated zone.
    let written: Option<Moment> = std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .map(Moment::from);
    let year = written
        .zip(zone.and_then(offset_of))
        .map(|(written, offset)| (written.with_timezone(&offset).year(), written));
    let (mut lines, mut without, mut yearless) = (0usize, 0usize, 0usize);
    for (at, line) in text
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
    {
        match line_of(line, zone, year) {
            None => without += 1,
            Some(Err(())) => crate::bail!(
                "{path}:{}: the time names no zone, so it cannot be put beside the others. State it: `--zone {name}=+08:00` (or `UTC`)",
                at + 1
            ),
            Some(Ok((moment, says))) => {
                lines += 1;
                if moment_of_syslog(line) {
                    yearless += 1;
                }
                let (from, to) = track.reach.unwrap_or((moment, moment));
                track.reach = Some((from.min(moment), to.max(moment)));
                if only.is_none_or(|only| only.is_match(line)) {
                    track.entries.push(Entry { at: moment, what: says, source: format!("{path}:{}", at + 1) });
                }
            }
        }
    }
    if lines == 0 {
        crate::bail!("{path}: no line holds a time such as 2027-01-10T09:41:00Z");
    }
    if only.is_some() {
        track.note = format!("{} of {lines} lines match", track.entries.len());
    }
    if without > 0 {
        let more = format!("{without} lines without a time are left out");
        track.note = if track.note.is_empty() {
            more
        } else {
            format!("{}; {more}", track.note)
        };
    }
    if let (true, Some((year, _))) = (yearless > 0, year) {
        let more = format!("{yearless} syslog lines name no year: {year}, when the file was last written, or the year before for a later month");
        track.note = if track.note.is_empty() {
            more
        } else {
            format!("{}; {more}", track.note)
        };
    }
    Ok(track)
}

/// Whether a line's time is the yearless syslog one, which no other form matched first.
fn moment_of_syslog(line: &str) -> bool {
    serde_json::from_str::<Value>(line).is_err()
        && moment(line, Some("+00:00")).is_none()
        && access_time(line).is_none()
        && syslog_time(line, Some("+00:00"), Some((2000, util::now()))).is_some()
}

/// A stated zone as `+08:00`: `Z`, `UTC` and `GMT` are `+00:00`, and `+0800` gains its colon.
fn normal_zone(zone: &str) -> Option<String> {
    let zone = match zone {
        "Z" | "UTC" | "GMT" => "+00:00".to_string(),
        zone if zone.len() == 5 && !zone.contains(':') => format!("{}:{}", &zone[..3], &zone[3..]),
        zone => zone.to_string(),
    };
    chrono::DateTime::parse_from_rfc3339(&format!("2000-01-01T00:00:00{zone}"))
        .ok()
        .map(|_| zone)
}

/// A stated zone as an offset.
fn offset_of(zone: &str) -> Option<chrono::FixedOffset> {
    let zone = normal_zone(zone)?;
    chrono::DateTime::parse_from_rfc3339(&format!("2000-01-01T00:00:00{zone}"))
        .ok()
        .map(|at| *at.offset())
}

/// Commits, placed where they came into the history. One written at another time says so.
fn code(roots: &[PathBuf], since: Moment, until: Moment) -> Track {
    let mut track = Track {
        name: "code".into(),
        ..Default::default()
    };
    let several = roots.len() > 1;
    for root in roots {
        let early = util::iso(since - TimeDelta::days(1));
        let (code, out, _) = util::git(
            root,
            &[
                "log",
                &format!("--since={early}"),
                "--format=%h%x1f%aI%x1f%cI%x1f%s",
                "HEAD",
            ],
        );
        if code != 0 {
            continue;
        }
        let name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        for line in out.lines() {
            let part: Vec<&str> = line.splitn(4, '\u{1f}').collect();
            let [hash, written, committed, subject] = part[..] else {
                continue;
            };
            let (Ok(written), Ok(at)) = (util::parse_iso(written), util::parse_iso(committed))
            else {
                continue;
            };
            let earlier = if (at - written).num_seconds().abs() > 60 {
                format!(" (written {})", util::iso(written))
            } else {
                String::new()
            };
            track.entries.push(Entry {
                at,
                what: format!("{subject}{earlier}"),
                source: if several {
                    format!("{name} {hash}")
                } else {
                    format!("commit {hash}")
                },
            });
        }
        // A shallow clone begins where its history was cut.
        let (_, starts, _) = util::git(root, &["log", "--max-parents=0", "--format=%cI", "HEAD"]);
        let starts = starts.lines().filter_map(|line| util::parse_iso(line).ok());
        let (_, shallow, _) = util::git(root, &["rev-parse", "--is-shallow-repository"]);
        if let Some(from) = if shallow.trim() == "true" {
            starts.max()
        } else {
            starts.min()
        } {
            let from = track.reach.map_or(from, |(held, _)| held.max(from));
            track.reach = Some((from, until.max(from)));
        }
    }
    track
}

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Recorded runs. What was purged took its index lines with it, so the record reaches back to its first line.
fn runs(projects: &[Project], until: Moment) -> Track {
    let mut track = Track {
        name: "runs".into(),
        ..Default::default()
    };
    for row in projects
        .iter()
        .flat_map(|project| crate::evidence::index_rows(&project.id()))
    {
        let Ok(at) = util::parse_iso(text(&row, "at")) else {
            continue;
        };
        let exit = row.get("exit_code").and_then(Value::as_i64).unwrap_or(0);
        let outcome = if exit == 0 {
            "PASS".to_string()
        } else {
            format!("FAIL({exit})")
        };
        let took = row.get("duration_s").and_then(Value::as_f64).unwrap_or(0.0);
        track.entries.push(Entry {
            at,
            what: format!("{outcome} {took} s `{}`", text(&row, "command")),
            source: text(&row, "id").to_string(),
        });
        let from = track.reach.map_or(at, |(from, _)| from.min(at));
        track.reach = Some((from, until.max(from)));
    }
    track
}

fn events(projects: &[Project], until: Moment) -> Track {
    let mut track = Track {
        name: "events".into(),
        ..Default::default()
    };
    let ids: Vec<String> = projects.iter().map(Project::id).collect();
    for row in crate::journal::all() {
        if !ids.iter().any(|id| id == text(&row, "project")) {
            continue;
        }
        let Ok(at) = util::parse_iso(text(&row, "ts")) else {
            continue;
        };
        let from = track.reach.map_or(at, |(from, _)| from.min(at));
        track.reach = Some((from, until.max(from)));
        let kind = text(&row, "kind");
        if QUIET.contains(&kind) {
            continue;
        }
        let more = ["title", "action", "what", "reason", "task"]
            .iter()
            .map(|key| text(&row, key))
            .find(|text| !text.is_empty())
            .unwrap_or("");
        track.entries.push(Entry {
            at,
            what: format!("{kind} {more}").trim().to_string(),
            source: format!("journal/{}.jsonl", at.format("%Y-%m")),
        });
    }
    track
}

/// The stretches of the window a track knows nothing about.
fn holes(track: &Track, since: Moment, until: Moment) -> Vec<(Moment, Moment)> {
    let Some((from, to)) = track.reach else {
        return vec![(since, until)];
    };
    let mut out = Vec::new();
    if from > since {
        out.push((since, from.min(until)));
    }
    let mut times: Vec<Moment> = track.entries.iter().map(|entry| entry.at).collect();
    times.sort();
    // Commits, runs and events come when they come. A stream that falls silent may have lost its source.
    if times.len() >= STREAM
        && !track.filtered
        && !["code", "runs", "events"].contains(&track.name.as_str())
    {
        let mut gaps: Vec<i64> = times
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).num_seconds())
            .collect();
        gaps.sort_unstable();
        let long = (gaps[gaps.len() / 2] * 10).max(60);
        let silent = times
            .windows(2)
            .filter(|pair| (pair[1] - pair[0]).num_seconds() > long);
        out.extend(silent.map(|pair| (pair[0].max(since), pair[1].min(until))));
    }
    if to < until {
        out.push((to.max(since), until));
    }
    out.retain(|(from, to)| from < to);
    out
}

/// The table: one row per event and per hole, in order.
fn table(mut tracks: Vec<Track>, since: Moment, until: Moment) -> String {
    for name in EXPECTED {
        if !tracks.iter().any(|track| track.name == name) {
            tracks.push(Track {
                name: name.to_string(),
                ..Default::default()
            });
        }
    }
    let rank = |name: &str| {
        EXPECTED
            .iter()
            .position(|known| *known == name)
            .unwrap_or(EXPECTED.len())
    };
    tracks.sort_by(|a, b| (rank(&a.name), &a.name).cmp(&(rank(&b.name), &b.name)));
    let mut rows: Vec<(Moment, Option<Moment>, &Track, &str, &str)> = Vec::new();
    for track in &tracks {
        for entry in track
            .entries
            .iter()
            .filter(|entry| entry.at >= since && entry.at <= until)
        {
            rows.push((entry.at, None, track, &entry.what, &entry.source));
        }
        for (from, to) in holes(track, since, until) {
            rows.push((from, Some(to), track, "**no data**", ""));
        }
    }
    rows.sort_by_key(|row| row.0);
    let events: Vec<usize> = (0..rows.len()).filter(|at| rows[*at].1.is_none()).collect();
    let mut unsure = vec![false; rows.len()];
    for (at, first) in events.iter().enumerate() {
        for second in &events[at + 1..] {
            let (a, b) = (&rows[*first], &rows[*second]);
            let apart = (b.0 - a.0).num_seconds();
            if apart > tracks.iter().map(|track| track.skew).max().unwrap_or(0) * 2 {
                break;
            }
            if a.2.name != b.2.name && apart <= a.2.skew + b.2.skew {
                unsure[*first] = true;
                unsure[*second] = true;
            }
        }
    }
    let days = since.date_naive() != until.date_naive();
    let shown = |at: Moment| {
        at.format(if days { "%m-%d %H:%M:%S" } else { "%H:%M:%S" })
            .to_string()
    };
    let mut out = format!(
        "{} to {} (UTC)\n\n| Time (UTC) | Track | What happened | Source |\n|---|---|---|---|\n",
        util::iso(since),
        util::iso(until)
    );
    for (at, (from, to, track, what, source)) in rows.iter().enumerate().take(ROWS) {
        let time = match to {
            Some(to) => format!("{} – {}", shown(*from), shown(*to)),
            None => format!("{}{}", if unsure[at] { "~" } else { "" }, shown(*from)),
        };
        out.push_str(&format!(
            "| {time} | {} | {} | {source} |\n",
            track.name,
            util::one_line(what, 140).replace('|', "\\|")
        ));
    }
    let mut notes = Vec::new();
    if rows.len() > ROWS {
        notes.push(format!(
            "{} later rows are not shown: narrow the window, or `--match <track>=<pattern>`",
            rows.len() - ROWS
        ));
    }
    if unsure.contains(&true) {
        notes.push("`~`: which came first is not known, the clocks cannot tell".to_string());
    }
    for track in &tracks {
        if track.skew > 0 {
            notes.push(format!(
                "{}: its clock may be off by {} s",
                track.name, track.skew
            ));
        }
        if !track.note.is_empty() {
            notes.push(format!("{}: {}", track.name, track.note));
        }
        if track.reach.is_none() && rank(&track.name) >= 3 {
            notes.push(format!(
                "{}: nothing imported (`--import {}=<file>`)",
                track.name, track.name
            ));
        }
    }
    for (at, note) in notes.iter().enumerate() {
        out.push_str(&format!("{}- {note}\n", if at == 0 { "\n" } else { "" }));
    }
    out.trim_end().to_string()
}

/// The timeline of `roots` between two moments, with what was imported.
pub fn draw(roots: &[PathBuf], since: Moment, until: Moment, asked: &Asked) -> Result<String> {
    if since >= until {
        crate::bail!(
            "the window is empty: {} is not before {}",
            util::iso(since),
            util::iso(until)
        );
    }
    let projects: Vec<Project> = roots.iter().map(|root| Project::new(root)).collect();
    let now = util::now();
    let mut tracks = vec![
        code(roots, since, now),
        runs(&projects, now),
        events(&projects, now),
    ];
    let zones = named("zone", &asked.zones)?;
    let skews = named("skew", &asked.skews)?;
    for (name, zone) in &zones {
        if !matches!(moment(&format!("2000-01-01T00:00:00{zone}"), None), Some(Ok((_, _, end))) if end == 19 + zone.len())
        {
            crate::bail!("--zone {name}={zone}: write `UTC` or the offset, such as `+08:00`");
        }
    }
    let mut only = BTreeMap::new();
    for (name, pattern) in named("match", &asked.matches)? {
        let pattern = Regex::new(&pattern)
            .map_err(|error| util::HarnessError::new(format!("--match {name}: {error}")))?;
        only.insert(name, pattern);
    }
    for (name, path) in named("import", &asked.imports)? {
        if tracks.iter().any(|track| track.name == name) {
            crate::bail!("`{name}` is read from this computer's own records: import the file under another name");
        }
        tracks.push(import(
            &name,
            &path,
            zones.get(&name).map(String::as_str),
            only.get(&name),
        )?);
    }
    for (what, name) in zones
        .keys()
        .map(|name| ("zone", name))
        .chain(only.keys().map(|name| ("match", name)))
        .chain(skews.keys().map(|name| ("skew", name)))
    {
        if !tracks.iter().any(|track| track.name == *name) {
            crate::bail!("--{what} names {name}, and there is no such track");
        }
    }
    for track in &mut tracks {
        if let Some(skew) = skews.get(&track.name) {
            track.skew = util::parse_duration(skew)?.num_seconds();
        }
    }
    Ok(table(tracks, since, until))
}

/// The repositories of a task, or the one we are in.
pub fn roots_of(task: Option<&crate::tasks::Task>, here: &Path) -> Vec<PathBuf> {
    let found: Vec<PathBuf> = task
        .map(crate::claims::projects)
        .unwrap_or_default()
        .into_iter()
        .map(|project| project.root)
        .filter(|root| root.is_dir())
        .collect();
    if found.is_empty() {
        vec![here.to_path_buf()]
    } else {
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn at(text: &str) -> Moment {
        util::parse_iso(text).unwrap()
    }

    fn commit(repo: &Path, written: &str, committed: &str, subject: &str) {
        let ok = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                subject,
            ])
            .current_dir(repo)
            .env("GIT_AUTHOR_DATE", written)
            .env("GIT_COMMITTER_DATE", committed)
            .status()
            .unwrap();
        assert!(ok.success());
    }

    fn rows(drawn: &str) -> Vec<String> {
        drawn
            .lines()
            .filter(|line| line.starts_with("| ") && !line.starts_with("| Time"))
            .map(String::from)
            .collect()
    }

    #[test]
    fn records_with_different_zones_stand_in_one_order_with_their_sources() {
        let mut home = Home::new("timeline-");
        let repo = home.dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        crate::testutil::git(&repo, &["git", "init", "-q", "-b", "main"]);
        commit(
            &repo,
            "2027-01-01T00:00:00Z",
            "2027-01-01T00:00:00Z",
            "start",
        );
        commit(
            &repo,
            "2027-01-10T09:41:00+08:00",
            "2027-01-10T09:41:00+08:00",
            "retry=3",
        );
        commit(
            &repo,
            "2027-01-08T00:00:00Z",
            "2027-01-10T02:30:00Z",
            "rebased",
        );
        let project = Project::new(&repo);
        home.set_more("HARNESS_NOW", "2027-01-10T01:50:00Z");
        let run = crate::evidence::run_recorded(
            &project,
            &crate::evidence::CommandSpec::Shell("exit 3".into()),
            "",
            "",
            None,
            &[],
            false,
            None,
        )
        .unwrap()
        .id;
        crate::journal::log(
            "task.new",
            Some(&project),
            vec![("title", Value::from("refunds | fail"))],
        );
        home.set_more("HARNESS_NOW", "2027-01-10T04:00:00Z");
        let deploys = home.dir.path().join("deploys.csv");
        std::fs::write(
            &deploys,
            "2027-01-10 10:02:00,v812 to prod\n  by ada\n2027-01-10 11:00:00,v813 to prod\n",
        )
        .unwrap();
        let asked = |zones: &[&str]| Asked {
            imports: vec![format!("deploy={}", deploys.display())],
            zones: util::strings(zones),
            ..Default::default()
        };
        let (since, until) = (at("2027-01-10T01:00:00Z"), at("2027-01-10T03:30:00Z"));
        // A file that names no zone is refused, not guessed.
        let refused = draw(&[repo.clone()], since, until, &asked(&[]))
            .unwrap_err()
            .message;
        assert!(
            refused.contains("deploys.csv:1: the time names no zone")
                && refused.contains("--zone deploy=+08:00"),
            "{refused}"
        );
        let drawn = draw(&[repo.clone()], since, until, &asked(&["deploy=+08:00"])).unwrap();
        let shown = rows(&drawn);
        let hash = |subject: &str| {
            util::git(&repo, &["log", "--format=%h", &format!("--grep={subject}")]).1
        };
        let file = deploys.display();
        for (row, start) in [
            "| 01:00:00 – 01:50:00 | runs | **no data** |  |".to_string(),
            "| 01:00:00 – 01:50:00 | events | **no data** |  |".to_string(),
            "| 01:00:00 – 02:02:00 | deploy | **no data** |  |".to_string(),
            "| 01:00:00 – 03:30:00 | config | **no data** |  |".to_string(),
            "| 01:00:00 – 03:30:00 | logs | **no data** |  |".to_string(),
            format!(
                "| 01:41:00 | code | retry=3 | commit {} |",
                hash("retry=3").trim()
            ),
            "| ~01:50:00 | runs | FAIL(3)".to_string(),
            "| ~01:50:00 | events | task.new refunds \\| fail | journal/2027-01.jsonl |"
                .to_string(),
            format!("| 02:02:00 | deploy | v812 to prod | {file}:1 |"),
            format!(
                "| 02:30:00 | code | rebased (written 2027-01-08T00:00:00Z) | commit {} |",
                hash("rebased").trim()
            ),
            format!("| 03:00:00 | deploy | v813 to prod | {file}:3 |"),
            "| 03:00:00 – 03:30:00 | deploy | **no data** |  |".to_string(),
        ]
        .iter()
        .enumerate()
        {
            assert!(
                shown[row].starts_with(start.as_str()),
                "{row}: {start}\n{drawn}"
            );
        }
        assert_eq!(shown.len(), 12, "{drawn}");
        assert!(shown[6].contains(&run), "{drawn}");
        assert!(
            drawn.contains("- deploy: 1 lines without a time are left out")
                && drawn.contains("- logs: nothing imported"),
            "{drawn}"
        );
        assert!(draw(
            &[repo.clone()],
            since,
            until,
            &asked(&["deploy=Asia/Shanghai"])
        )
        .unwrap_err()
        .message
        .contains("write `UTC` or the offset"));
        assert_eq!(
            drawn,
            draw(&[repo.clone()], since, until, &asked(&["deploy=+08:00"])).unwrap()
        );
    }

    #[test]
    fn clocks_that_disagree_leave_the_order_open() {
        let track = |name: &str, skew, time: &str| Track {
            name: name.into(),
            entries: vec![Entry {
                at: at(time),
                what: "x".into(),
                source: "s".into(),
            }],
            reach: Some((at("2027-01-10T00:00:00Z"), at("2027-01-11T00:00:00Z"))),
            skew,
            ..Default::default()
        };
        let drawn = |skew| {
            table(
                vec![
                    track("a", skew, "2027-01-10T01:00:00Z"),
                    track("b", 0, "2027-01-10T01:00:04Z"),
                ],
                at("2027-01-10T00:30:00Z"),
                at("2027-01-10T02:00:00Z"),
            )
        };
        assert!(!drawn(3).contains("~"));
        assert!(
            drawn(5).contains("| ~01:00:00 | a ")
                && drawn(5).contains("| ~01:00:04 | b ")
                && drawn(5).contains("a: its clock may be off by 5 s")
        );
    }

    #[test]
    fn a_log_that_falls_silent_has_a_hole_and_a_filter_does_not_make_one() {
        let dir = util::TempDir::new("timeline-log-").unwrap();
        let path = dir.path().join("app.jsonl");
        let line = |minute: u32, second: u32| {
            format!("{{\"time\":\"2027-01-10T10:{minute:02}:{second:02}Z\",\"level\":\"info\",\"msg\":\"m{minute}\"}}\n")
        };
        let mut held: String = (0..30).map(|second| line(4, second * 2)).collect();
        // A trace has no time of its own, and does not hide the silence.
        held.push_str("  at main.rs:3\n");
        held.push_str(&line(41, 0));
        std::fs::write(&path, held).unwrap();
        let (since, until) = (at("2027-01-10T10:04:00Z"), at("2027-01-10T10:41:00Z"));
        let read =
            |only: Option<&Regex>| import("logs", path.to_str().unwrap(), None, only).unwrap();
        assert_eq!(
            holes(&read(None), since, until),
            [(at("2027-01-10T10:04:58Z"), until)]
        );
        let only = Regex::new("m41").unwrap();
        let filtered = read(Some(&only));
        assert_eq!(
            (filtered.entries.len(), filtered.note.as_str()),
            (
                1,
                "1 of 31 lines match; 1 lines without a time are left out"
            )
        );
        assert!(holes(&filtered, since, until).is_empty());
        assert_eq!(
            line_of("{\"ts\":1799575260,\"event\":\"up\"}", None, None),
            Some(Ok((at("2027-01-10T10:01:00Z"), "up".into())))
        );
        assert!(
            bound("2027-01-10T10:00:00").is_err()
                && bound("2h").is_ok()
                && bound("2027-01-10T10:00Z").is_ok()
        );
    }

    #[test]
    fn an_access_log_and_an_old_syslog_are_read_as_they_are() {
        let dir = util::TempDir::new("timeline-formats-").unwrap();
        // nginx's combined format, exactly as it writes it: the zone is in every line.
        let access = dir.path().join("access.log");
        std::fs::write(
            &access,
            "203.0.113.7 - - [10/Jan/2027:09:41:00 +0800] \"GET /refunds HTTP/1.1\" 502 157 \"-\" \"curl/8.5.0\"\n\
             198.51.100.2 - ada [10/Jan/2027:09:41:05 +0800] \"POST /refunds/9 HTTP/1.1\" 200 12 \"-\" \"app/2.1\"\n",
        )
        .unwrap();
        let read = import("logs", access.to_str().unwrap(), None, None).unwrap();
        let got: Vec<(Moment, &str)> = read
            .entries
            .iter()
            .map(|entry| (entry.at, entry.what.as_str()))
            .collect();
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0].0, at("2027-01-10T01:41:00Z"));
        assert_eq!(
            got[0].1,
            "203.0.113.7 - - \"GET /refunds HTTP/1.1\" 502 157 \"-\" \"curl/8.5.0\""
        );
        assert_eq!(got[1].0, at("2027-01-10T01:41:05Z"));
        assert!(read.note.is_empty(), "{}", read.note);

        // The old BSD syslog form names neither zone nor year.
        let syslog = dir.path().join("messages");
        std::fs::write(&syslog, "Dec 31 23:59:00 web1 cron[1]: rotate\n<30>Jan 10 09:41:00 web1 nginx[812]: upstream timed out\n").unwrap();
        let file = std::fs::File::options().write(true).open(&syslog).unwrap();
        file.set_modified(at("2027-01-10T12:00:00Z").into())
            .unwrap();
        drop(file);
        let refused = import("logs", syslog.to_str().unwrap(), None, None)
            .unwrap_err()
            .message;
        assert!(
            refused.contains("messages:1: the time names no zone")
                && refused.contains("--zone logs="),
            "{refused}"
        );
        let read = import("logs", syslog.to_str().unwrap(), Some("+0800"), None).unwrap();
        let got: Vec<(Moment, &str)> = read
            .entries
            .iter()
            .map(|entry| (entry.at, entry.what.as_str()))
            .collect();
        // December is the year before the file was written; January the year it was.
        assert_eq!(
            got,
            [
                (at("2026-12-31T15:59:00Z"), "web1 cron[1]: rotate"),
                (
                    at("2027-01-10T01:41:00Z"),
                    "web1 nginx[812]: upstream timed out"
                )
            ]
        );
        assert_eq!(read.note, "2 syslog lines name no year: 2027, when the file was last written, or the year before for a later month");
    }
}
