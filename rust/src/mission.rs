//! Project-local outcome counters. No ids, decision contents, paths or durations leave this module.
use crate::{economics, paths, tasks, telemetry, util};
use std::path::Path;

fn active_project() -> Option<paths::Project> {
    if !telemetry::enabled() {
        return None;
    }
    // Resolution may select a different repository via --project or a machine-wide default.
    // Telemetry policy is selected by cwd. Never attribute another checkout's task to that policy.
    paths::project_at(&std::env::current_dir().ok()?)
}
fn scoped(root: &Path) -> bool {
    active_project().is_some_and(|p| p.root == util::realpath(root))
}
fn emit(metrics: &[(&str, u64)]) {
    let _ = telemetry::capture("mission", metrics);
}
pub(crate) fn event(root: &Path, metric: &'static str) {
    if scoped(root) {
        emit(&[(metric, 1)])
    }
}
pub(crate) fn reverted(task_id: &str) {
    // The candidate queue may contain suggestions from other projects or no project.
    if !task_id.is_empty() && telemetry::enabled() {
        if let Ok(task) = tasks::load(task_id) {
            event(Path::new(&task.root), "evolve_reverted");
        }
    }
}
pub(crate) fn approval(key: &str, approved: bool) {
    if let Some(p) = active_project() {
        if crate::auth::project_key(Some(&p)) == key {
            emit(&[(
                if approved {
                    "approval_granted"
                } else {
                    "approval_denied"
                },
                1,
            )]);
        }
    }
}
pub(crate) fn handoff(task: &tasks::Task, portable: bool) {
    if scoped(Path::new(&task.root)) {
        emit(&[
            ("handoff_checked", 1),
            ("handoff_portable", u64::from(portable)),
        ]);
    }
}
pub(crate) fn transition(task: &tasks::Task, previous: &str) {
    let metric = match (previous, task.state.as_str()) {
        ("cancelled", "paused") => "task_reopened",
        ("cancelled", "cancelled") => return,
        (_, "cancelled") => "task_cancelled",
        _ => return,
    };
    event(Path::new(&task.root), metric);
}
pub(crate) fn closed(task: &tasks::Task, results: &[tasks::ItemResult]) {
    if !scoped(Path::new(&task.root)) {
        return;
    }
    // Reuse the validated snapshot rather than running any acceptance commands again.
    let score = if results.is_empty() {
        None
    } else {
        economics::score_from_results(task, util::now(), results).ok()
    };
    emit(&closure_metrics(score.as_ref()));
}
pub(crate) fn closure_metrics(score: Option<&economics::Score>) -> Vec<(&'static str, u64)> {
    let mut metrics = vec![("task_closed", 1)];
    if let Some(s) = score {
        let i = &s.indicators;
        metrics.extend([
            ("closure_scored", 1),
            ("closure_qualified", u64::from(i.all_ok())),
            ("autonomy_scored", 1),
            (
                "qualified_without_nudge",
                u64::from(i.all_ok() && s.human_attention.nudges == 0),
            ),
            (
                "qualified_without_decision",
                u64::from(i.all_ok() && s.human_attention.decisions == 0),
            ),
            ("dod_ok", u64::from(i.dod_ok)),
            ("clock_ok", u64::from(i.clock_ok)),
            ("attention_ok", u64::from(i.attention_ok)),
            ("asks_hygiene_ok", u64::from(i.asks_hygiene_ok)),
            ("decision_count", s.human_attention.decisions.max(0) as u64),
            ("nudge_count", s.human_attention.nudges.max(0) as u64),
            (
                "waited_external",
                u64::from(s.coordination.waiting_seconds > 0),
            ),
        ]);
    }
    metrics
}

// Only a task-filtered report that was already requested by the user is sampled.
// Never infer a task's token cost from partial sources or re-open a transcript.
pub(crate) fn usage_observed(root: &Path, rows: &[crate::usage::Row]) {
    if scoped(root) {
        emit(&[(usage_band(rows), 1)]);
    }
}

fn usage_band(rows: &[crate::usage::Row]) -> &'static str {
    if rows.is_empty() {
        return "usage_unknown";
    }
    let mut total = 0_i64;
    for row in rows {
        let Some(tokens) = &row.tokens else {
            return "usage_unknown";
        };
        if row.unknown != 0 {
            return "usage_unknown";
        }
        for count in [
            tokens.input,
            tokens.output,
            tokens.cache_read,
            tokens.cache_write,
        ] {
            if count < 0 {
                return "usage_unknown";
            }
            total = total.saturating_add(count);
        }
    }
    match total {
        ..=10_000 => "usage_le_10k",
        ..=100_000 => "usage_le_100k",
        ..=1_000_000 => "usage_le_1m",
        _ => "usage_gt_1m",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_complete_usage_reports_get_a_band() {
        let mut row = crate::usage::Row::default();
        row.tokens = Some(economics::ledger::Usage {
            input: 9_999,
            output: 1,
            ..Default::default()
        });
        assert_eq!(usage_band(&[]), "usage_unknown");
        assert_eq!(usage_band(std::slice::from_ref(&row)), "usage_le_10k");
        assert_eq!(usage_band(&[row.clone(), row.clone()]), "usage_le_100k");
        let mut partial = row.clone();
        partial.unknown = 1;
        assert_eq!(usage_band(&[row, partial]), "usage_unknown");
    }
    #[test]
    fn missing_score_is_unknown_not_failure() {
        assert_eq!(closure_metrics(None), vec![("task_closed", 1)]);
    }
}
