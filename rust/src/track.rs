//! What each engineer on this machine has done, by area and by the layer the work was done at: who could
//! take the next piece of work, and what says so. It reads closure lines, never an engineer's own words.
//!
//! Nobody is scored or promoted here. A layer is what the task stated; harness does not judge it.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

use crate::bail;
use crate::config;
use crate::journal;
use crate::machine;
use crate::paths::{self, Project};
use crate::tasks::{self, layer_code, layer_rank, Task};
use crate::util::{self, Result};
use crate::worker;

/// How many tasks one line names.
const NAMED: usize = 3;

/// What the closure line says about whoever did the work, at the moment it closed. Read later it would be
/// what they know by then, and nobody could tell a better harness from more context.
pub fn at_close(project: &Project, task: &Task) -> Vec<(&'static str, Value)> {
    let owners = config::load_project(project)
        .map(|config| config.owners)
        .unwrap_or_default();
    let files = task.result.iter().flat_map(|result| &result.files);
    let areas: BTreeSet<&str> = files
        .flat_map(|file| tasks::owners_of(&owners, file))
        .collect();
    let knows = serde_json::json!({
        "lessons": crate::memory::lessons(None, true).len(),
        "memories": crate::memory::memories(None, "").len(),
        "playbooks": crate::methods::pages_in(&paths::home()).len(),
    });
    let mut said = vec![
        ("harness", Value::String(crate::VERSION.to_string())),
        ("knows", knows),
    ];
    if !task.layer.is_empty() {
        said.push(("layer", Value::String(task.layer.clone())));
    }
    if !areas.is_empty() {
        said.push(("areas", serde_json::json!(areas)));
    }
    said
}

struct Work {
    task: String,
    /// `demo`, or `demo/payments` where the project names who owns what.
    areas: Vec<String>,
    layer: String,
    /// `harness 0.2.8`, and the model when it is known.
    with: String,
    /// Nobody had to correct it, send a claim back or finish it by hand.
    clean: bool,
    reviewed: bool,
}

fn text(line: &Value, key: &str) -> String {
    line.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn count(line: &Value, group: &str, key: &str) -> u64 {
    line.get(group)
        .and_then(|group| group.get(key))
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

fn work(line: &Value) -> Work {
    let project = text(line, "project");
    let named = line
        .get("areas")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    let mut areas: Vec<String> = named.map(|area| format!("{project}/{area}")).collect();
    if areas.is_empty() {
        areas.push(project);
    }
    let with =
        [("harness", "harness "), ("model", "")].map(|(key, before)| (before, text(line, key)));
    let with = with
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(before, value)| format!("{before}{value}"));
    let dod = line
        .get("dod")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    let stopped = ["hand-fix", "correction", "claim"]
        .iter()
        .map(|kind| count(line, "signals", kind))
        .sum::<u64>();
    Work {
        task: text(line, "task"),
        areas,
        layer: text(line, "layer"),
        with: with.collect::<Vec<_>>().join(", "),
        clean: stopped + count(line, "messages", "feedback") == 0,
        reviewed: dod
            .into_iter()
            .any(|item| text(item, "id") == "reviewed" && text(item, "status") == "pass"),
    }
}

/// Every task closed in this home, the latest last. A task that closed twice counts once, as it closed last.
fn works(home: &Path) -> Vec<Work> {
    let mut seen = BTreeSet::new();
    let lines = journal::all_in(home)
        .into_iter()
        .rev()
        .filter(|line| text(line, "kind") == "closure");
    let mut works: Vec<Work> = lines
        .map(|line| work(&line))
        .filter(|work| seen.insert(work.task.clone()))
        .collect();
    works.reverse();
    works
}

fn in_area(wanted: &str, area: &str) -> bool {
    wanted.is_empty() || area == wanted || area.split('/').any(|part| part == wanted)
}

fn row(layer: &str, works: &[&Work]) -> String {
    let clean = works.iter().filter(|work| work.clean).count();
    let reviewed = works.iter().filter(|work| work.reviewed).count();
    let latest: Vec<&str> = works
        .iter()
        .rev()
        .take(NAMED)
        .map(|work| work.task.as_str())
        .collect();
    let with: BTreeSet<&str> = works
        .iter()
        .map(|work| work.with.as_str())
        .filter(|with| !with.is_empty())
        .collect();
    let with = if with.is_empty() {
        String::new()
    } else {
        format!(
            "; with {}",
            with.into_iter().collect::<Vec<_>>().join(" / ")
        )
    };
    format!(
        "    {:<9} {} closed, {clean} without a correction, {reviewed} reviewed by somebody else{with} [{}]",
        if layer.is_empty() { "no layer" } else { layer_code(layer) },
        works.len(),
        latest.join(", ")
    )
}

/// What the engineers of this machine have done in `area`, at `layer` or above. Empty means any.
pub fn page(area: &str, layer: &str) -> Result<String> {
    let layer = tasks::normalize_layer(layer)?;
    let least = layer_rank(&layer).filter(|_| !layer.is_empty());
    let names = machine::names();
    if names.is_empty() {
        bail!("no engineer on this machine yet: `harness setup` makes the first one");
    }
    let (mut out, mut without) = (Vec::new(), Vec::new());
    for name in names {
        let home = machine::engineer_home(&name);
        let mine = util::realpath(&home) == util::realpath(&paths::home());
        if !mine && worker::cross_org_refusal(&home).is_some() {
            out.push(format!(
                "{name}\n    works for another organization: not read"
            ));
            continue;
        }
        let works = works(&home);
        let mut rows: BTreeMap<&str, BTreeMap<(usize, &str), Vec<&Work>>> = BTreeMap::new();
        for work in &works {
            // A line without a layer comes first, and never answers a question about one.
            let rank = if work.layer.is_empty() {
                0
            } else {
                layer_rank(&work.layer).unwrap_or(0) + 1
            };
            if least.is_some_and(|least| rank < least + 1) {
                continue;
            }
            for named in work.areas.iter().filter(|named| in_area(area, named)) {
                rows.entry(named)
                    .or_default()
                    .entry((rank, &work.layer))
                    .or_default()
                    .push(work);
            }
        }
        if rows.is_empty() {
            without.push(name);
            continue;
        }
        out.push(name);
        for (area, layers) in rows {
            out.push(format!("  {area}"));
            out.extend(
                layers
                    .iter()
                    .rev()
                    .map(|((_, layer), works)| row(layer, works)),
            );
        }
    }
    if !without.is_empty() {
        out.push(format!(
            "Nothing on record for this: {}.",
            without.join(", ")
        ));
    }
    out.push("From closed tasks only, in no order of merit. The layer is what each task stated. Who takes the next one is yours to decide.".to_string());
    Ok(out.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    use crate::testutil::{engineer_dir, Home};

    fn closed(home: &Path, line: Value) {
        std::fs::create_dir_all(home.join("journal")).unwrap();
        util::append_jsonl(&home.join("journal/2026-12.jsonl"), &line).unwrap();
    }

    fn line(task: &str, layer: &str, more: Value) -> Value {
        let mut line = json!({"kind": "closure", "project": "shop", "task": task, "layer": layer, "areas": ["payments"], "harness": "0.2.8"});
        line.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        line
    }

    #[test]
    fn who_has_done_such_work_is_read_from_closed_tasks_and_nobody_is_rated() {
        let home = Home::new("track-");
        let (ada, bob) = (
            engineer_dir(&home.machine(), "ada"),
            engineer_dir(&home.machine(), "bob"),
        );
        for (at, id) in [(&ada, "ada"), (&bob, "bob")] {
            std::fs::create_dir_all(at).unwrap();
            std::fs::write(
                at.join("engineer.toml"),
                format!("[engineer]\nid = \"{id}\"\n"),
            )
            .unwrap();
        }
        closed(
            &ada,
            line(
                "T-1",
                "system",
                json!({"dod": [{"id": "reviewed", "status": "pass"}]}),
            ),
        );
        closed(
            &ada,
            line("T-2", "system", json!({"messages": {"feedback": 1}})),
        );
        closed(&ada, line("T-3", "task", json!({"areas": ["web"]})));
        // Closed, reopened and closed again: once, as it closed last.
        closed(
            &bob,
            line("T-4", "system", json!({"signals": {"claim": 1}})),
        );
        closed(&bob, line("T-4", "task", json!({})));
        closed(
            &bob,
            line("T-5", "", json!({"areas": null, "harness": null})),
        );

        let all = page("", "").unwrap();
        for said in [
            "  shop/payments\n    P7        2 closed, 1 without a correction, 1 reviewed by somebody else; with harness 0.2.8 [T-2, T-1]",
            "  shop/web\n    P5        1 closed, 1 without a correction, 0 reviewed",
            "bob\n  shop\n    no layer  1 closed, 1 without a correction, 0 reviewed by somebody else [T-5]\n  shop/payments\n    P5        1 closed, 1 without",
        ] {
            assert!(all.contains(said), "{said}\n---\n{all}");
        }

        let able = page("payments", "P7").unwrap();
        assert!(
            able.contains("ada\n  shop/payments\n    P7") && !able.contains("shop/web"),
            "{able}"
        );
        assert!(able.contains("Nothing on record for this: bob."), "{able}");
        assert!(
            page("shop", "P5").unwrap().contains("T-3"),
            "a project is an area too"
        );
        assert!(page("", "P12").is_err());
    }

    #[test]
    fn another_organizations_engineer_is_not_read() {
        let mut home = Home::new("track-org-");
        home.set_more("HARNESS_ENGINEER", "default");
        for (name, org) in [("default", "one"), ("eve", "two")] {
            let at = engineer_dir(&home.machine(), name);
            std::fs::create_dir_all(&at).unwrap();
            std::fs::write(
                at.join("engineer.toml"),
                format!("[engineer]\nid = \"{name}\"\n"),
            )
            .unwrap();
            let record = json!({"schema": "harness.worker/v1", "id": name, "org": org, "owner": name, "engineer": name, "executions": []});
            std::fs::write(at.join("worker.json"), record.to_string()).unwrap();
            closed(&at, line(&format!("T-{name}"), "system", json!({})));
        }
        let page = page("", "").unwrap();
        assert!(
            page.contains("T-default") && !page.contains("T-eve"),
            "{page}"
        );
        assert!(
            page.contains("eve\n    works for another organization: not read"),
            "{page}"
        );
    }
}
