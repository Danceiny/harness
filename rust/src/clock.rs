//! Time sense.
//!
//! A model has no clock: left alone it works the same way whether one hour or one
//! week remains. Every prompt therefore carries the wall-clock time, the time left
//! on the task in hand and a *mode* derived from it, and each mode says what to do
//! differently: how much to plan, how wide to fan out, how deep to verify, how long
//! to wait for a human.
use std::fmt;

use chrono::TimeDelta;

use crate::inbox;
use crate::paths::Project;
use crate::util::{self, Moment, Result};

/// How urgent the time left is: overdue, blitz (≤1h), sprint (≤4h), standard (≤24h), deep, open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Overdue,
    Blitz,
    Sprint,
    Standard,
    Deep,
    Open,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Overdue => "overdue",
            Mode::Blitz => "blitz",
            Mode::Sprint => "sprint",
            Mode::Standard => "standard",
            Mode::Deep => "deep",
            Mode::Open => "open",
        }
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

pub const MODES: [Mode; 6] = [
    Mode::Overdue,
    Mode::Blitz,
    Mode::Sprint,
    Mode::Standard,
    Mode::Deep,
    Mode::Open,
];

// Upper bound of each mode, in seconds of time left.
const BOUNDS: [(Mode, i64); 3] = [
    (Mode::Blitz, 3600),
    (Mode::Sprint, 4 * 3600),
    (Mode::Standard, 24 * 3600),
];

/// What each mode says to do differently, in the order a prompt shows it.
pub fn guidance(mode: Mode) -> &'static [&'static str] {
    match mode {
        Mode::Overdue => &[
            "The deadline has passed. Tell the human now: what is done, what is left, the new estimate — or cut scope.",
            "Then work as in blitz mode until it lands.",
        ],
        Mode::Blitz => &[
            "Under an hour. One goal: cut scope to the must-have and say what you cut.",
            "Fan out now: anything independent runs in parallel (subagents, background commands).",
            "Verify narrowly: the one check that proves the change, then the project gate once. No audits, no refactors.",
            "Never wait: if something needs the human, ask once (urgent) and take the branch that can be undone.",
            "Use the flagship model directly for the hard part; skip delegation overhead for small steps.",
        ],
        Mode::Sprint => &[
            "A few hours. Plan in five minutes, write the plan in the handoff, then execute.",
            "Work side by side only where it pays, and integrate early.",
            "Verify each lane with its own tests, then the project gate once at the end.",
            "Wait for a human only with other work in hand; at the limit take the reversible branch.",
            "Delegate mechanical work to the flash tier; keep design and review on the flagship.",
        ],
        Mode::Standard => &[
            "Within a day. Write the plan and the acceptance in the handoff before coding.",
            "Delegate execution to the flash tier, review with the flagship; parallel lanes where files do not overlap.",
            "Walk the whole test pyramid: unit, integration, API, end to end.",
            "Batch questions to the human; keep other work in hand while they wait.",
            "Fix what you find on the way: defects, dead code, stale tests.",
        ],
        Mode::Deep => &[
            "More than a day. Design first: alternatives, trade-offs, a decision record.",
            "Build the checks and tools that repay themselves over the task; pay down the debt you touch.",
            "Work in checkpoints; keep the handoff current — expect another model or machine to continue.",
            "Batch authorizations and keep other lanes moving while they wait.",
            "Spend flagship time on architecture and review; everything else goes to the flash tier.",
        ],
        Mode::Open => &["No deadline is set: work at the standard pace, and set one if the task grows (`harness task due`)."],
    }
}

/// What a mode allows. The one table every part reads that needs a limit; a project changes its numbers in
/// `[time.<mode>]` ([`limits_in`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Tasks worked on side by side in the background ([`crate::lanes`]).
    pub lanes: usize,
    /// How long to wait for a human before taking the branch that can be undone.
    pub wait: TimeDelta,
    /// Time for checks beyond the least the change owes: `further = true` on a `[[dod.item]]`.
    pub checks: TimeDelta,
}

pub fn limits(mode: Mode) -> Limits {
    let (lanes, wait, checks) = match mode {
        Mode::Overdue => (3, 0, 0),
        Mode::Blitz => (3, 0, 15),
        Mode::Sprint => (3, 15, 45),
        Mode::Standard => (3, 2 * 60, 3 * 60),
        Mode::Deep => (4, 8 * 60, 8 * 60),
        Mode::Open => (2, 2 * 60, 3 * 60),
    };
    Limits {
        lanes,
        wait: TimeDelta::minutes(wait),
        checks: TimeDelta::minutes(checks),
    }
}

/// The limits of `mode` with the project's own numbers, as the human accepted them.
pub fn limits_in(project: Option<&Project>, mode: Mode) -> Limits {
    project.map_or_else(
        || limits(mode),
        |project| crate::contract::limits(project, mode),
    )
}

/// The share of the time left that checks beyond the least may take, in percent.
pub const CHECKS_SHARE: i32 = 30;

/// How long checks beyond the least may run in all, `spent` of it included: the limit of the mode, or
/// [`CHECKS_SHARE`] of the time that was left before they began, whichever is lower.
pub fn checks_cap(limits: &Limits, remaining: Option<TimeDelta>, spent: TimeDelta) -> TimeDelta {
    match remaining {
        None => limits.checks,
        Some(left) => limits
            .checks
            .min((left.max(TimeDelta::zero()) + spent) * CHECKS_SHARE / 100),
    }
}

/// The longest span of time that falls in `mode`; deep and open have none.
pub fn span(mode: Mode) -> Option<TimeDelta> {
    let mode = if mode == Mode::Overdue {
        Mode::Blitz
    } else {
        mode
    };
    BOUNDS
        .iter()
        .find(|(known, _)| *known == mode)
        .map(|(_, seconds)| TimeDelta::seconds(*seconds))
}

pub fn shown(time: TimeDelta) -> String {
    if time == TimeDelta::zero() {
        "0m".to_string()
    } else {
        util::human_delta(time)
    }
}

/// The limits in one sentence, for the agent.
pub fn limits_line(limits: &Limits, remaining: Option<TimeDelta>) -> String {
    let cap = checks_cap(limits, remaining, TimeDelta::zero());
    format!(
        "Limits: {} lanes side by side, {} of waiting for a human, {} for checks beyond the least.",
        limits.lanes,
        shown(limits.wait),
        shown(cap)
    )
}

/// The three times of a task record, exactly as the files carry them.
///
/// The `Task` type itself is ported in a later wave; until then a caller lends the ISO strings it
/// already has.
#[derive(Debug, Clone, Copy, Default)]
pub struct Times<'a> {
    pub started: Option<&'a str>,
    pub created: Option<&'a str>,
    pub deadline: Option<&'a str>,
}

/// The task in hand, as far as the clock cares: what a prompt line names and the times it reads.
#[derive(Debug, Clone, Copy)]
pub struct Task<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub times: Times<'a>,
}

/// Where the task stands in time.
#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub now: Moment,
    pub deadline: Option<Moment>,
    pub remaining: Option<TimeDelta>,
    pub elapsed: Option<TimeDelta>,
    /// The share of the time budget spent, capped at 9.99 — the number ``%d%%`` shows.
    pub used: Option<f64>,
    pub mode: Mode,
}

pub fn mode_for(remaining: Option<TimeDelta>) -> Mode {
    let Some(seconds) = remaining.map(|remaining| remaining.num_seconds()) else {
        return Mode::Open;
    };
    if seconds < 0 {
        return Mode::Overdue;
    }
    for (mode, bound) in BOUNDS {
        if seconds <= bound {
            return mode;
        }
    }
    Mode::Deep
}

/// Python's ``round()``: ties go to the even neighbour, not always up.
fn py_round(value: f64) -> i64 {
    let lower = value.floor();
    if value - lower == 0.5 && (lower as i64) % 2 == 0 {
        lower as i64
    } else {
        (value + 0.5).floor() as i64
    }
}

pub fn status(times: Option<Times>, moment: Option<Moment>) -> Result<Status> {
    let moment = moment.unwrap_or_else(util::now);
    let mut out = Status {
        now: moment,
        deadline: None,
        remaining: None,
        elapsed: None,
        used: None,
        mode: Mode::Open,
    };
    let Some(times) = times else { return Ok(out) };
    let started = match times.started.filter(|text| !text.is_empty()) {
        Some(text) => Some(util::parse_iso(text)?),
        None => None,
    };
    if let Some(started) = started {
        out.elapsed = Some(moment.signed_duration_since(started));
    }
    if let Some(deadline) = times.deadline.filter(|text| !text.is_empty()) {
        let deadline = util::parse_iso(deadline)?;
        out.deadline = Some(deadline);
        out.remaining = Some(deadline.signed_duration_since(moment));
        // The budget runs from when work began, or from when the task was created if it never began.
        let origin = match started {
            Some(started) => Some(started),
            None => match times.created.filter(|text| !text.is_empty()) {
                Some(created) => Some(util::parse_iso(created)?),
                None => None,
            },
        };
        if let Some(origin) = origin {
            let budget = deadline.signed_duration_since(origin).num_seconds() as f64;
            if budget > 0.0 {
                let share = moment.signed_duration_since(origin).num_seconds() as f64 / budget;
                out.used = Some(share.max(0.0).min(9.99));
            }
        }
    }
    out.mode = mode_for(out.remaining);
    Ok(out)
}

pub fn due_phrase(state: &Status) -> String {
    match state.remaining {
        None => "no deadline".to_string(),
        Some(remaining) if remaining.num_seconds() < 0 => {
            format!("overdue by {}", util::human_delta(-remaining))
        }
        Some(remaining) => format!("due in {}", util::human_delta(remaining)),
    }
}

/// ``due in 3h10m [sprint] · 42% of the time used`` — the part of a prompt line about time.
pub fn line(times: Option<Times>, moment: Option<Moment>) -> Result<String> {
    let state = status(times, moment)?;
    let mut text = format!("{} [{}]", due_phrase(&state), state.mode.as_str());
    let ahead = state
        .remaining
        .is_some_and(|remaining| remaining.num_seconds() >= 0);
    if let (Some(used), true) = (state.used, ahead) {
        text += &format!(" · {}% of the time used", py_round(used * 100.0));
    }
    Ok(text)
}

/// Is the human around? (``here`` | ``recent`` | ``away`` | ``unknown``, time since they last spoke).
pub fn presence(
    project: &Project,
    moment: Option<Moment>,
    window_minutes: i64,
) -> (&'static str, Option<TimeDelta>) {
    let moment = moment.unwrap_or_else(util::now);
    let history = inbox::messages(project);
    let Some(last) = history.last() else {
        return ("unknown", None);
    };
    // A time a damaged log mangled is no time at all.
    let Ok(last_spoke) = util::parse_iso(&last.at) else {
        return ("unknown", None);
    };
    let age = moment.signed_duration_since(last_spoke);
    if age <= TimeDelta::minutes(window_minutes) {
        return ("here", Some(age));
    }
    if age <= TimeDelta::hours(2) {
        return ("recent", Some(age));
    }
    ("away", Some(age))
}

/// The full clock report (`harness clock`).
pub fn render(
    task: Option<&Task>,
    project: Option<&Project>,
    moment: Option<Moment>,
    with_guidance: bool,
) -> Result<String> {
    let moment = moment.unwrap_or_else(util::now);
    let state = status(task.map(|task| task.times), Some(moment))?;
    let mut lines = vec![format!(
        "Now: {} ({})",
        util::local_stamp(moment),
        util::iso(moment)
    )];
    match task {
        Some(task) => {
            lines.push(format!("Task: {} ({})", task.title, task.id));
            match state.deadline {
                Some(deadline) => lines.push(format!(
                    "Due: {} — {}",
                    util::local_stamp(deadline),
                    due_phrase(&state)
                )),
                None => lines.push("Due: no deadline".to_string()),
            }
            if let Some(elapsed) = state.elapsed {
                let used = state
                    .used
                    .map(|used| format!(" ({}% of the time used)", py_round(used * 100.0)))
                    .unwrap_or_default();
                lines.push(format!("Elapsed: {}{}", util::human_delta(elapsed), used));
            }
        }
        None => lines.push("Task: none in hand".to_string()),
    }
    if let Some(project) = project {
        let (where_about, age) = presence(project, Some(moment), 15);
        if let Some(age) = age {
            lines.push(format!(
                "Human: last spoke {} ago ({})",
                util::human_delta(age),
                where_about
            ));
        }
    }
    let limits = limits_in(project, state.mode);
    lines.push(format!(
        "Mode: {} — wait for a human at most {} before taking the branch that can be undone",
        state.mode.as_str(),
        shown(limits.wait)
    ));
    lines.push(limits_line(&limits, state.remaining));
    if with_guidance {
        lines.extend(
            guidance(state.mode)
                .iter()
                .map(|text| format!("  - {}", text)),
        );
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;

    use super::*;
    use crate::testutil::Env;
    use crate::util::TempDir;

    /// A scratch engineer home with the clock pinned; `env` holds the process-wide lock.
    struct World {
        dir: TempDir,
        env: Env,
    }

    fn world(at: &str) -> World {
        let dir = TempDir::new("clock-").expect("a scratch directory");
        let env = Env::set(&[
            (
                "HARNESS_HOME",
                dir.path().join("home").to_str().expect("utf-8 path"),
            ),
            ("HARNESS_NOW", at),
        ]);
        World { dir, env }
    }

    impl World {
        fn project(&self) -> Project {
            Project::new(self.dir.path().join("repo"))
        }

        fn advance(&mut self, at: &str) {
            self.env.set_more("HARNESS_NOW", at);
        }
    }

    fn moment(text: &str) -> Moment {
        util::parse_iso(text).unwrap()
    }

    fn at(moment: &str) -> Env {
        Env::set(&[("HARNESS_NOW", moment)])
    }

    /// The default task of the Python tests: begun at midnight, no deadline.
    fn a_times(deadline: Option<&'static str>) -> Times<'static> {
        Times {
            started: Some("2026-01-01T00:00:00Z"),
            created: Some("2026-01-01T00:00:00Z"),
            deadline,
        }
    }

    fn a_task(deadline: Option<&'static str>) -> Task<'static> {
        Task {
            id: "T-20260101-add-retry",
            title: "Add retry",
            times: a_times(deadline),
        }
    }

    fn hours(count: i64) -> TimeDelta {
        TimeDelta::hours(count)
    }

    fn state_with(remaining: Option<TimeDelta>) -> Status {
        Status {
            now: moment("2026-01-01T00:00:00Z"),
            deadline: None,
            remaining,
            elapsed: None,
            used: None,
            mode: mode_for(remaining),
        }
    }

    // --- modes ---------------------------------------------------------------------------------------------

    #[test]
    fn no_deadline_is_open() {
        assert_eq!(mode_for(None), Mode::Open);
    }

    #[test]
    fn a_deadline_already_passed_is_overdue() {
        assert_eq!(mode_for(Some(TimeDelta::seconds(-1))), Mode::Overdue);
        assert_eq!(mode_for(Some(hours(-30))), Mode::Overdue);
    }

    #[test]
    fn up_to_one_hour_left_is_blitz() {
        for left in [TimeDelta::zero(), TimeDelta::minutes(30), hours(1)] {
            assert_eq!(mode_for(Some(left)), Mode::Blitz, "{}", left);
        }
    }

    #[test]
    fn more_than_an_hour_and_up_to_four_is_sprint() {
        for left in [hours(1) + TimeDelta::seconds(1), hours(4)] {
            assert_eq!(mode_for(Some(left)), Mode::Sprint, "{}", left);
        }
    }

    #[test]
    fn more_than_four_hours_and_up_to_a_day_is_standard() {
        for left in [hours(4) + TimeDelta::seconds(1), hours(24)] {
            assert_eq!(mode_for(Some(left)), Mode::Standard, "{}", left);
        }
    }

    #[test]
    fn more_than_a_day_is_deep() {
        for left in [hours(24) + TimeDelta::seconds(1), TimeDelta::days(30)] {
            assert_eq!(mode_for(Some(left)), Mode::Deep, "{}", left);
        }
    }

    #[test]
    fn every_mode_has_guidance_and_a_wait_budget() {
        for mode in MODES {
            assert!(!guidance(mode).is_empty(), "{}", mode);
            assert!(limits(mode).wait >= TimeDelta::zero(), "{}", mode);
        }
    }

    // --- status --------------------------------------------------------------------------------------------

    #[test]
    fn status_reads_the_frozen_clock() {
        let times = a_times(Some("2026-01-01T06:00:00Z"));
        let _guard = at("2026-01-01T03:00:00Z");
        let state = status(Some(times), None).unwrap();
        assert_eq!(state.now, moment("2026-01-01T03:00:00Z"));
        assert_eq!(state.deadline, Some(moment("2026-01-01T06:00:00Z")));
        assert_eq!(state.remaining, Some(hours(3)));
        assert_eq!(state.elapsed, Some(hours(3)));
        assert_eq!(state.mode, Mode::Sprint);
    }

    #[test]
    fn the_mode_changes_as_the_clock_moves_toward_the_deadline() {
        let times = Times {
            started: Some("2025-12-30T00:00:00Z"),
            created: Some("2025-12-30T00:00:00Z"),
            deadline: Some("2026-01-02T00:00:00Z"),
        };
        let expected = [
            ("2025-12-31T00:00:00Z", Mode::Deep),
            ("2026-01-01T00:00:00Z", Mode::Standard),
            ("2026-01-01T20:00:00Z", Mode::Sprint),
            ("2026-01-01T23:00:00Z", Mode::Blitz),
            ("2026-01-02T00:00:00Z", Mode::Blitz),
            ("2026-01-02T00:00:01Z", Mode::Overdue),
        ];
        for (now, mode) in expected {
            let _guard = at(now);
            assert_eq!(status(Some(times), None).unwrap().mode, mode, "{}", now);
        }
    }

    #[test]
    fn status_reports_the_share_of_the_time_budget_used() {
        let times = a_times(Some("2026-01-01T04:00:00Z"));
        let _guard = at("2026-01-01T01:00:00Z");
        let used = status(Some(times), None).unwrap().used.unwrap();
        assert!((used - 0.25).abs() < 1e-9);
    }

    #[test]
    fn the_budget_runs_from_creation_when_the_task_never_started() {
        let times = Times {
            started: None,
            created: Some("2026-01-01T00:00:00Z"),
            deadline: Some("2026-01-01T10:00:00Z"),
        };
        let _guard = at("2026-01-01T05:00:00Z");
        let state = status(Some(times), None).unwrap();
        assert!((state.used.unwrap() - 0.5).abs() < 1e-9);
        assert_eq!(state.elapsed, None);
    }

    #[test]
    fn the_share_used_is_capped_long_after_the_deadline() {
        let times = a_times(Some("2026-01-01T01:00:00Z"));
        let _guard = at("2026-03-01T00:00:00Z");
        assert_eq!(status(Some(times), None).unwrap().used, Some(9.99));
    }

    #[test]
    fn without_a_task_there_is_no_deadline() {
        let _guard = at("2026-01-01T00:00:00Z");
        let state = status(None, None).unwrap();
        assert_eq!(state.mode, Mode::Open);
        assert_eq!(state.remaining, None);
        assert_eq!(state.now, moment("2026-01-01T00:00:00Z"));
    }

    #[test]
    fn a_task_without_a_deadline_is_open_but_counts_elapsed_time() {
        let _guard = at("2026-01-01T02:30:00Z");
        let state = status(Some(a_times(None)), None).unwrap();
        assert_eq!(state.mode, Mode::Open);
        assert_eq!(state.elapsed, Some(TimeDelta::minutes(150)));
        assert_eq!(state.used, None);
    }

    #[test]
    fn an_explicit_moment_wins_over_the_clock() {
        let times = a_times(Some("2026-01-01T06:00:00Z"));
        let _guard = at("2026-01-01T00:00:00Z");
        let state = status(Some(times), Some(moment("2026-01-01T05:30:00Z"))).unwrap();
        assert_eq!(state.remaining, Some(TimeDelta::minutes(30)));
        assert_eq!(state.mode, Mode::Blitz);
    }

    // --- phrases and lines ----------------------------------------------------------------------------------

    #[test]
    fn due_phrase_says_how_long_is_left_or_how_late_it_is() {
        assert_eq!(
            due_phrase(&state_with(Some(TimeDelta::minutes(42)))),
            "due in 42m"
        );
        assert_eq!(
            due_phrase(&state_with(Some(TimeDelta::days(2) + hours(4)))),
            "due in 2d4h"
        );
        assert_eq!(
            due_phrase(&state_with(Some(-(hours(1) + TimeDelta::minutes(5))))),
            "overdue by 1h5m"
        );
        assert_eq!(due_phrase(&state_with(None)), "no deadline");
    }

    #[test]
    fn line_states_time_left_mode_and_share_used() {
        let times = a_times(Some("2026-01-01T04:00:00Z"));
        let _guard = at("2026-01-01T01:00:00Z");
        assert_eq!(
            line(Some(times), None).unwrap(),
            "due in 3h [sprint] · 25% of the time used"
        );
    }

    #[test]
    fn line_for_an_overdue_task_says_how_late_and_drops_the_share() {
        let times = a_times(Some("2026-01-01T04:00:00Z"));
        let _guard = at("2026-01-01T04:10:00Z");
        assert_eq!(line(Some(times), None).unwrap(), "overdue by 10m [overdue]");
    }

    #[test]
    fn line_without_a_deadline_says_so() {
        let _guard = at("2026-01-01T04:10:00Z");
        assert_eq!(
            line(Some(a_times(None)), None).unwrap(),
            "no deadline [open]"
        );
        assert_eq!(line(None, None).unwrap(), "no deadline [open]");
    }

    // --- wait budgets and the report ------------------------------------------------------------------------

    #[test]
    fn wait_budgets_shrink_as_the_deadline_nears() {
        assert_eq!(limits(Mode::Overdue).wait, TimeDelta::zero());
        assert_eq!(limits(Mode::Blitz).wait, TimeDelta::zero());
        assert_eq!(limits(Mode::Sprint).wait, TimeDelta::minutes(15));
        assert_eq!(limits(Mode::Standard).wait, hours(2));
        assert_eq!(limits(Mode::Deep).wait, hours(8));
        assert_eq!(limits(Mode::Open).wait, limits(Mode::Standard).wait);
    }

    #[test]
    fn render_states_the_wait_budget_of_the_mode_in_hand() {
        let cases = [
            ("2026-01-01T03:30:00Z", Mode::Blitz, "0m"),
            ("2026-01-01T01:00:00Z", Mode::Sprint, "15m"),
            ("2025-12-31T12:00:00Z", Mode::Standard, "2h"),
            ("2025-12-29T00:00:00Z", Mode::Deep, "8h"),
            ("2026-01-01T05:00:00Z", Mode::Overdue, "0m"),
        ];
        let times = Times {
            started: Some("2025-12-28T00:00:00Z"),
            created: Some("2025-12-28T00:00:00Z"),
            deadline: Some("2026-01-01T04:00:00Z"),
        };
        for (now, mode, wait) in cases {
            let _guard = at(now);
            let text = render(
                Some(&Task {
                    id: "T",
                    title: "T",
                    times,
                }),
                None,
                None,
                true,
            )
            .unwrap();
            assert!(
                text.contains(&format!(
                    "Mode: {} — wait for a human at most {} ",
                    mode.as_str(),
                    wait
                )),
                "{}:\n{}",
                now,
                text
            );
        }
    }

    #[test]
    fn render_lists_the_guidance_of_the_mode_unless_asked_not_to() {
        let _guard = at("2026-01-01T00:00:00Z");
        let task = a_task(Some("2026-01-01T02:00:00Z"));
        let text = render(Some(&task), None, None, true).unwrap();
        let bare = render(Some(&task), None, None, false).unwrap();
        for advice in guidance(Mode::Sprint) {
            assert!(text.contains(&format!("  - {}", advice)), "{}", advice);
            assert!(!bare.contains(advice), "{}", advice);
        }
    }

    #[test]
    fn render_names_the_task_its_due_time_and_elapsed_share() {
        let task = a_task(Some("2026-01-01T04:00:00Z"));
        let _guard = at("2026-01-01T01:00:00Z");
        let text = render(Some(&task), None, None, true).unwrap();
        assert!(text.contains("(2026-01-01T01:00:00Z)"), "{}", text);
        assert!(
            text.contains("Task: Add retry (T-20260101-add-retry)"),
            "{}",
            text
        );
        assert!(text.contains("due in 3h"), "{}", text);
        assert!(
            text.contains("Elapsed: 1h (25% of the time used)"),
            "{}",
            text
        );
    }

    #[test]
    fn render_without_a_task_says_none_is_in_hand() {
        let _guard = at("2026-01-01T00:00:00Z");
        let text = render(None, None, None, true).unwrap();
        assert!(text.contains("Task: none in hand"), "{}", text);
        assert!(text.contains("Mode: open"), "{}", text);
    }

    // --- presence -------------------------------------------------------------------------------------------

    #[test]
    fn presence_is_unknown_before_the_human_has_spoken() {
        let world = world("2026-01-01T00:00:00Z");
        let project = world.project();
        assert_eq!(presence(&project, None, 15), ("unknown", None));
    }

    #[test]
    fn presence_follows_the_time_since_the_human_last_spoke() {
        let mut world = world("2026-01-01T00:00:00Z");
        let project = world.project();
        crate::inbox::add(&project, "please add retries", "S1", "prompt").unwrap();
        for (now, where_about) in [
            ("2026-01-01T00:15:00Z", "here"),
            ("2026-01-01T02:00:00Z", "recent"),
            ("2026-01-01T02:00:01Z", "away"),
        ] {
            world.advance(now);
            assert_eq!(presence(&project, None, 15).0, where_about, "{}", now);
        }
    }

    #[test]
    fn render_with_a_project_says_when_the_human_last_spoke() {
        let mut world = world("2026-01-01T00:00:00Z");
        let project = world.project();
        crate::inbox::add(&project, "please add retries", "S1", "prompt").unwrap();
        world.advance("2026-01-01T00:03:00Z");
        let text = render(None, Some(&project), None, true).unwrap();
        assert!(text.contains("Human: last spoke 3m ago (here)"), "{}", text);
    }
}
