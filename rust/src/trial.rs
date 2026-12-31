//! A new release on one machine first: how work went with it here, against the release before, and the
//! human's word that lets the machines that wait for this engineer have it ([`crate::update`]).
//!
//! It counts what the closure lines hold. The tasks differ, so it shows what happened, not why.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::bail;
use crate::exchange;
use crate::journal;
use crate::paths;
use crate::record::MIN_CLOSED_TASKS;
use crate::update::{self, Version};
use crate::util::{HarnessError, Result};

/// What went less than smoothly, and where the closure line counts it.
const COUNTED: [(&str, &[&[&str]]); 7] = [
    ("stopped at the gate", &[&["blocks"]]),
    (
        "corrected by the human",
        &[&["signals", "correction"], &["messages", "feedback"]],
    ),
    ("claims sent back", &[&["signals", "claim"]]),
    ("finished by hand", &[&["signals", "hand-fix"]]),
    ("got stuck", &[&["signals", "stall"]]),
    ("asked for permission", &[&["auth", "requests"]]),
    ("checks waived", &[]),
];

#[derive(Default)]
struct Side {
    closed: usize,
    first: String,
    models: BTreeSet<String>,
    counts: [u64; COUNTED.len()],
}

fn text<'a>(line: &'a Value, key: &str) -> &'a str {
    line.get(key).and_then(Value::as_str).unwrap_or("")
}

/// The tasks closed in this home by the release they closed with. One that closed twice counts as it closed last.
fn sides() -> BTreeMap<Version, Side> {
    let mut last = BTreeMap::new();
    for line in journal::all_in(&paths::home()) {
        if text(&line, "kind") == "closure" {
            last.insert(text(&line, "task").to_string(), line);
        }
    }
    let mut sides = BTreeMap::<Version, Side>::new();
    for line in last.values() {
        let Some(version) = update::stable(text(line, "harness")) else {
            continue;
        };
        let side = sides.entry(version).or_default();
        side.closed += 1;
        let at = text(line, "closed_at");
        if side.first.is_empty() || at < side.first.as_str() {
            side.first = at.to_string();
        }
        if !text(line, "model").is_empty() {
            side.models.insert(text(line, "model").to_string());
        }
        for (count, (name, paths)) in side.counts.iter_mut().zip(COUNTED) {
            *count += paths
                .iter()
                .filter_map(|path| path.iter().try_fold(line, |at, key| at.get(*key))?.as_u64())
                .sum::<u64>();
            if name == "checks waived" {
                let dod = line
                    .get("dod")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten();
                *count += dod.filter(|item| text(item, "status") == "waived").count() as u64;
            }
        }
    }
    sides
}

fn current() -> Result<Version> {
    update::stable(crate::VERSION).ok_or_else(|| {
        HarnessError::new(format!("harness {} is no stable release", crate::VERSION))
    })
}

/// This release against the one before it, by what this engineer closed with each.
pub fn page() -> Result<String> {
    let (now, sides) = (current()?, sides());
    let none = Side::default();
    let new = sides.get(&now).unwrap_or(&none);
    let old = sides.range(..now).next_back();
    let shown = crate::VERSION;
    let mut out = Vec::new();
    match old {
        None => out.push(format!(
            "harness {shown}, with nothing on record from a release before it"
        )),
        Some((version, _)) => out.push(format!(
            "harness {shown} against {}, by the tasks this engineer closed with each",
            update::show(*version)
        )),
    }
    let old = old.map(|(version, side)| (update::show(*version), side));
    let mut row = |name: &str, new: String, old: Option<String>| {
        out.push(
            format!("  {name:<24}{new:<18}{}", old.unwrap_or_default())
                .trim_end()
                .to_string(),
        )
    };
    row(
        "",
        shown.to_string(),
        old.as_ref().map(|(version, _)| version.clone()),
    );
    row(
        "tasks closed",
        new.closed.to_string(),
        old.as_ref().map(|(_, side)| side.closed.to_string()),
    );
    let cell = |side: &Side, at: usize| match side.counts[at] {
        0 => "0".to_string(),
        count => format!("{count} ({:.1} a task)", count as f64 / side.closed as f64),
    };
    for (at, (name, _)) in COUNTED.iter().enumerate() {
        row(
            name,
            cell(new, at),
            old.as_ref().map(|(_, side)| cell(side, at)),
        );
    }
    let few = |side: &Side| side.closed < MIN_CLOSED_TASKS;
    if few(new) || old.as_ref().is_some_and(|(_, side)| few(side)) {
        out.push(format!(
            "Too few to compare: it takes {MIN_CLOSED_TASKS} closed tasks with each."
        ));
    }
    if let Some((version, side)) = old.as_ref().filter(|(_, side)| side.models != new.models) {
        let models = |side: &Side| {
            if side.models.is_empty() {
                "unknown".to_string()
            } else {
                side.models.iter().cloned().collect::<Vec<_>>().join(", ")
            }
        };
        out.push(format!(
            "The models differ too: {} with {shown}, {} with {version}.",
            models(new),
            models(side)
        ));
    }
    out.push("The tasks differ, so this shows what happened, not why. What the release changed: `harness self changes`.".to_string());
    out.extend(exchange::waiting()?);
    Ok(out.join("\n"))
}

/// The human's word that this release is good for the machines that wait for this engineer.
pub fn vouch(release: bool, by: &str) -> Result<Vec<String>> {
    if !release {
        bail!("this harness is no installed release, and other machines install releases only: release it, then try that");
    }
    let closed = sides().get(&current()?).map_or(0, |side| side.closed);
    if closed == 0 {
        bail!(
            "no task closed with harness {} here yet: there is nothing to go by",
            crate::VERSION
        );
    }
    if !exchange::joined()? {
        bail!("other machines hear it through the repository you share: `harness exchange join <repository>` first");
    }
    if by.is_empty() {
        return Err(HarnessError::refused(format!(
            "letting other machines have a release is the human's to say. Show them this, then name their message (--from M-n):\n{}\n\
             Machines that wait for this engineer install {} by themselves after it.",
            page()?,
            crate::VERSION
        )));
    }
    exchange::vouch(crate::VERSION, closed, by)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    use crate::testutil::Home;
    use crate::util;

    fn closed(task: &str, harness: &str, blocks: u64, more: Value) {
        let mut fields = vec![
            ("task", json!(task)),
            ("closed_at", json!(util::iso(util::now()))),
            ("harness", json!(harness)),
            ("blocks", json!(blocks)),
        ];
        let more = more.as_object().unwrap().clone();
        fields.extend(
            more.iter()
                .map(|(key, value)| (key.as_str(), value.clone())),
        );
        journal::log("closure", None, fields);
    }

    #[test]
    fn a_release_is_held_against_the_one_before_it_by_what_was_closed() {
        let _home = Home::new("trial-");
        assert!(page()
            .unwrap()
            .contains("nothing on record from a release before it"));
        assert!(vouch(false, "M-1")
            .unwrap_err()
            .message
            .contains("no installed release"));
        assert!(vouch(true, "M-1")
            .unwrap_err()
            .message
            .contains("nothing to go by"));
        for n in 0..4 {
            closed(
                &format!("T-old-{n}"),
                "0.1.9",
                2,
                json!({"model": "one", "signals": {"correction": 1}, "messages": {"feedback": 1}}),
            );
        }
        closed("T-older", "0.1.10", 9, json!({}));
        closed("T-oldest", "0.1.0", 50, json!({}));
        closed("T-none", "", 50, json!({}));
        for n in 0..2 {
            closed(
                &format!("T-new-{n}"),
                crate::VERSION,
                0,
                json!({"model": "two", "dod": [{"id": "x", "status": "waived"}, {"id": "y", "status": "pass"}]}),
            );
        }
        let said = page().unwrap();
        assert!(
            said.contains("against 0.1.10,"),
            "ten comes after nine\n{said}"
        );
        assert!(said.contains("Too few to compare"));
        // The task closes again, with the release before: that is where it counts.
        closed("T-older", "0.1.9", 0, json!({"model": "one"}));
        closed("T-new-2", crate::VERSION, 1, json!({"model": "two"}));
        let said = page().unwrap();
        for line in [
            "  tasks closed            3                 5\n",
            "  stopped at the gate     1 (0.3 a task)    8 (1.6 a task)\n",
            "  corrected by the human  0                 8 (1.6 a task)\n",
            "  checks waived           2 (0.7 a task)    0\n",
            "The models differ too: two with ",
        ] {
            assert!(said.contains(line), "{line}\n{said}");
        }
        assert!(!said.contains("Too few"), "{said}");
        assert!(vouch(true, "M-1")
            .unwrap_err()
            .message
            .contains("exchange join"));
    }
}
