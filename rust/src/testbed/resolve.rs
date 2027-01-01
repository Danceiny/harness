//! Resolve first (H8): when a task starts, read what each project check needs of its environment,
//! before any work is done, so a gap that only a person can close is asked about in the first minute
//! rather than found when the check finally runs.
//!
//! Only what the environment has to offer is checked here: equalities, `one_of`, versions and
//! premises. What depends on the task's own work (`bound`, `isolate`, `claim`, windows) is checked
//! when the item runs, and is only counted.

use std::collections::BTreeMap;

use serde_json::Value;

use super::protocol::NeedsHuman;
use super::run;
use super::spec::{Constraint, Spec};
use super::TaskBinding;
use crate::paths::Project;
use crate::util;

/// What one item found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub item: String,
    /// The environment offers what the item needs, as far as it can be read now.
    pub ready: bool,
    /// One line: what is ready, what is missing, who was asked.
    pub line: String,
}

/// Draft an ask for what a provider says only a person can give, once per open ask.
pub fn draft_ask(task_id: &str, needed: &NeedsHuman, item_id: &str) {
    let what = format!("{} (for {item_id})", needed.what);
    let open = crate::asks::open(task_id).unwrap_or_default();
    if !open
        .iter()
        .any(|ask| ask.what == util::one_line(&what, 300))
    {
        let _ = crate::asks::add(
            task_id,
            &what,
            &needed.owner,
            item_id,
            "the environment needs it",
            None,
        );
    }
}

/// The spec of a project item: its `[dod.item.env]` with `on` pairs as equalities.
pub fn item_spec(item: &Value) -> Option<std::result::Result<Spec, String>> {
    let mut whole = item
        .get("env")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let Some(on) = item.get("on").and_then(Value::as_object) {
        for (key, value) in on {
            let value = value
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| value.to_string());
            whole.entry(key.clone()).or_insert(Value::String(value));
        }
    }
    if whole.is_empty() {
        return None;
    }
    Some(Spec::parse(&whole).map_err(|error| error.message))
}

fn table(item: &Value, name: &str) -> BTreeMap<String, String> {
    item.get(name)
        .and_then(Value::as_object)
        .map(|pairs| {
            pairs
                .iter()
                .map(|(key, value)| {
                    (
                        key.clone(),
                        value
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| value.to_string()),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Whether a constraint is about what the environment offers, and can be read before any work.
fn before_work(constraint: &Constraint) -> bool {
    matches!(
        constraint,
        Constraint::Equals { .. }
            | Constraint::OneOf { .. }
            | Constraint::AtLeastVersion { .. }
            | Constraint::AtLeast { .. }
    )
}

/// Resolve every project item of `project` that says what it must run on, for `task_id`. Items in
/// the contract's order; items without an environment are left out. Asks are drafted on the task.
pub fn resolve(project: &Project, task_id: &str) -> Vec<Resolved> {
    resolve_items(project, task_id, false)
}

pub fn resolve_items(project: &Project, task_id: &str, discovery_only: bool) -> Vec<Resolved> {
    let terms = crate::contract::in_force(project);
    let mut out = Vec::new();
    let mut task_info = None;
    for (item_id, item) in terms
        .get("items")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        if discovery_only && item["discover"] != true {
            continue;
        }
        let provider_name = item.get("provider").and_then(Value::as_str).unwrap_or("");
        let spec = match item_spec(item) {
            Some(Ok(spec)) => spec,
            Some(Err(why)) => {
                out.push(Resolved {
                    item: item_id.clone(),
                    ready: false,
                    line: format!("env: {why}"),
                });
                continue;
            }
            None if provider_name.is_empty() && item["discover"] != true => continue,
            None => Spec::default(),
        };
        if item.get("discover").and_then(Value::as_bool) == Some(true) {
            let (task, changed) = task_info.get_or_insert_with(|| {
                let task = crate::tasks::load(task_id).ok();
                let changed = task
                    .as_ref()
                    .and_then(|t| crate::tasks::changed_files(&project.root, t).ok().flatten());
                (task, changed)
            });
            if let Some(paths) = item["when"].as_array() {
                if !paths.is_empty()
                    && !task
                        .as_ref()
                        .is_some_and(|t| super::selection::hinted(item, t))
                    && changed.as_ref().is_some_and(|files| {
                        !files.iter().any(|f| {
                            paths
                                .iter()
                                .filter_map(Value::as_str)
                                .any(|p| util::glob_match(f, p))
                        })
                    })
                {
                    continue;
                }
            }
            let choice = (|| -> crate::util::Result<_> {
                if provider_name.is_empty() {
                    crate::bail!("discover requires a provider")
                }
                let m = run::find_provider(&project.root, provider_name)?;
                let reads = table(item, "read");
                let sources = run::Sources {
                    root: &project.root,
                    task: task_id,
                    reads: &reads,
                    provider: Some(&m),
                };
                let plan = super::stage::Plan::of(item.as_object().expect("project item"))?;
                let binding = run::binding(
                    &project.root,
                    task.as_ref()
                        .map(|t| t.baselines.as_slice())
                        .unwrap_or_default(),
                );
                super::selection::select(&sources, &spec, &plan, item_id, &binding)
            })();
            let (ready, line) = match choice {
                Ok(c) if c.prepare.is_empty() => (
                    true,
                    format!("selected {} on {}", c.instance, provider_name),
                ),
                Ok(c) => (
                    false,
                    format!(
                        "selected {} on {}; prepare on check: {}",
                        c.instance,
                        provider_name,
                        c.prepare
                            .iter()
                            .map(|p| p.0.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ),
                Err(e) => (false, e.message),
            };
            out.push(Resolved {
                item: item_id.clone(),
                ready,
                line,
            });
            continue;
        }
        out.push(resolve_one(
            project,
            task_id,
            item_id,
            item,
            &spec,
            provider_name,
        ));
    }
    out
}

fn matrix_jobs(setting: Option<&str>) -> usize {
    setting
        .and_then(|s| s.parse().ok())
        .filter(|n| (1..=8).contains(n))
        .unwrap_or(1)
}

/// Bound both the worker count and the number of pending responses. Only reads run
/// concurrently. Diagnostics and asks stay on the calling thread in matrix order.
fn read_matrix<T: Sync, R: Send>(
    cells: &[T],
    jobs: usize,
    read: impl Fn(&T) -> R + Sync,
    mut apply: impl FnMut(&T, R),
) {
    for batch in cells.chunks(jobs) {
        if let [cell] = batch {
            apply(cell, read(cell));
            continue;
        }
        std::thread::scope(|scope| {
            let read = &read;
            let handles: Vec<_> = batch[1..]
                .iter()
                .map(|cell| scope.spawn(move || read(cell)))
                .collect();
            apply(&batch[0], read(&batch[0]));
            for (cell, handle) in batch[1..].iter().zip(handles) {
                apply(cell, handle.join().expect("matrix reader panicked"));
            }
        });
    }
}

fn resolve_one(
    project: &Project,
    task_id: &str,
    item_id: &str,
    item: &Value,
    spec: &Spec,
    provider_name: &str,
) -> Resolved {
    let gap = |line: String| Resolved {
        item: item_id.to_string(),
        ready: false,
        line,
    };
    let manifest = if provider_name.is_empty() {
        None
    } else {
        match run::find_provider(&project.root, provider_name) {
            Ok(manifest) => Some(manifest),
            Err(error) => return gap(error.message),
        }
    };
    let now_rules: Vec<_> = spec
        .rules
        .iter()
        .filter(|rule| before_work(&rule.constraint))
        .cloned()
        .collect();
    let later = spec.rules.len() - now_rules.len();
    let later_note = if later == 0 {
        String::new()
    } else {
        format!("; {later} more checked when it runs")
    };
    let now_spec = Spec { rules: now_rules };
    if now_spec.rules.is_empty() {
        return Resolved {
            item: item_id.to_string(),
            ready: true,
            line: format!("nothing to read before the work{later_note}"),
        };
    }
    let reads = table(item, "read");
    let sources = run::Sources {
        root: &project.root,
        reads: &reads,
        provider: manifest.as_ref(),
        task: task_id,
    };
    let keys = now_spec.keys_to_read();
    let cells = now_spec.expand();
    let mut problems = Vec::new();
    let jobs = matrix_jobs(std::env::var("HARNESS_TESTBED_JOBS").ok().as_deref());
    read_matrix(
        &cells,
        jobs,
        |cell_spec| {
            let cell = if cells.len() > 1 {
                run::cell_of(&now_spec, cell_spec)
            } else {
                BTreeMap::new()
            };
            let result = run::identify(&sources, &keys, &cell);
            (cell, result)
        },
        |cell_spec, (cell, result)| {
            let at = if cell.is_empty() {
                String::new()
            } else {
                format!(
                    " (cell {})",
                    cell.iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            let found = match result {
                Ok(found) => found,
                Err(error) => {
                    problems.push(format!("cannot read{at}: {}", error.message));
                    return;
                }
            };
            if let Some(needed) = &found.needs_human {
                draft_ask(task_id, needed, item_id);
                problems.push(format!(
                    "needs {} from {}{at}: an ask is drafted (`harness ask list`)",
                    needed.what, needed.owner
                ));
                return;
            }
            let read = super::under_test_of(&found.fingerprint);
            let wrong = cell_spec.check(
                &found.fingerprint,
                &TaskBinding::default(),
                task_id,
                &[],
                &util::iso(util::now()),
            );
            problems.extend(
                wrong
                    .iter()
                    .map(|miss| format!("{}{at}", run::mismatch_text(cell_spec, miss, &read))),
            );
        },
    );
    if problems.is_empty() {
        Resolved {
            item: item_id.to_string(),
            ready: true,
            line: format!("ready: {}{later_note}", now_spec.describe()),
        }
    } else {
        gap(problems.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn matrix_parallelism_is_explicit_and_bounded() {
        for setting in [None, Some("0"), Some("9"), Some("many")] {
            assert_eq!(matrix_jobs(setting), 1);
        }
        assert_eq!(matrix_jobs(Some("8")), 8);
        assert_eq!(matrix_jobs(Some("3")), 3);
    }

    #[test]
    fn matrix_preserves_errors_and_order_across_batches() {
        let cells = [0, 1, 2, 3, 4];
        for jobs in [1, 2] {
            let mut results = Vec::new();
            let barrier = std::sync::Barrier::new(jobs);
            read_matrix(
                &cells,
                jobs,
                |&n| {
                    if n < 4 {
                        barrier.wait();
                    }
                    if n == 1 {
                        Err(n)
                    } else {
                        Ok(n)
                    }
                },
                |&n, result| {
                    assert_eq!(n, results.len());
                    results.push(result);
                },
            );
            assert_eq!(results, [Ok(0), Err(1), Ok(2), Ok(3), Ok(4)]);
        }
    }

    #[test]
    fn only_what_the_environment_offers_is_read_before_the_work() {
        let spec = item_spec(&json!({
            "on": {"hw": "B"},
            "env": {"code.*": {"bound": "task"}, "route.lane": {"isolate": "task"}, "data.rows": {"at_least": 2}}
        }))
        .unwrap()
        .unwrap();
        let now: Vec<&str> = spec
            .rules
            .iter()
            .filter(|rule| before_work(&rule.constraint))
            .map(|rule| rule.key.as_str())
            .collect();
        assert_eq!(now, ["data.rows", "hw"]);
        assert!(item_spec(&json!({"run": "true"})).is_none());
        assert!(item_spec(&json!({"env": {"x": {"nonsense": 1}}}))
            .unwrap()
            .is_err());
    }
}
