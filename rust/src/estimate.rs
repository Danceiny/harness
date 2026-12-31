//! How the dates an engineer gave compare with what happened, for that engineer alone.
//!
//! A plan is the first date a task was given; what happened is when it closed. Both are measured from the
//! moment the date was given, on the calendar: nights, waits and pauses are in it, because the time worked
//! on one task is not on record. It reads one engineer's own home. Nobody is ranked or compared, and a date
//! is never changed here.
use std::collections::{BTreeSet, HashMap};

use chrono::TimeDelta;
use serde_json::Value;

use crate::asks;
use crate::bail;
use crate::evidence;
use crate::fundamentals;
use crate::journal;
use crate::lifecycle;
use crate::requirements;
use crate::tasks::{self, Task};
use crate::util::{self, Moment, Result};

/// How far back, unless told otherwise. A habit changes, so old plans have to fall out of it.
pub const DAYS: i64 = 90;
/// Fewer plans than this have no typical value.
const FEW: usize = 5;
/// A new date is only spoken to after this many plans…
const MANY: usize = 8;
/// …of which three in four ran over by at least this much.
const OVER: f64 = 1.2;

/// One date given to a task, or taken away, and when.
struct Given {
    at: Moment,
    due: Option<Moment>,
    mine: bool,
}

struct Plan {
    task: Task,
    given: Moment,
    due: Moment,
    closed: Moment,
    /// The later dates, oldest first.
    moves: Vec<(Moment, Option<Moment>)>,
}

/// Why a task is not among the plans.
#[derive(Clone, Copy, PartialEq)]
enum Out {
    NoDate,
    Late,
    Lost,
    Clock,
    Part,
    Other,
}

const OUTS: [(Out, &str); 6] = [
    (Out::NoDate, "had no date that you gave, or only the date of the task they belong to"),
    (Out::Late, "got their date when more than half of the work, or the date itself, was already past"),
    (Out::Part, "are parts of a task that is counted whole"),
    (Out::Other, "are incidents, looks after a release, debts or improvements: their date is not an estimate"),
    (Out::Lost, "had their date changed, and the first one is not on record"),
    (Out::Clock, "carry times that do not add up, as after a clock was set back"),
];

#[derive(Default)]
struct Found {
    plans: Vec<Plan>,
    out: Vec<Out>,
    /// Open tasks past the first date they were given.
    overdue: usize,
    cancelled: usize,
}

impl Plan {
    /// How long it took, for each unit of time it was given.
    fn times(&self) -> f64 {
        (self.closed - self.given).num_seconds() as f64
            / (self.due - self.given).num_seconds() as f64
    }

    /// The first time the date was put off or taken away.
    fn moved(&self) -> Option<Moment> {
        self.moves
            .iter()
            .find(|(_, to)| to.is_none_or(|to| to > self.due))
            .map(|(at, _)| *at)
    }
}

/// The date each task began with, as the journal keeps it.
type Began = HashMap<String, Option<String>>;

fn began() -> Began {
    let text =
        |event: &Value, key: &str| event.get(key).and_then(Value::as_str).map(str::to_string);
    journal::tail(usize::MAX, &["task.new", "task.fork"], "")
        .iter()
        .filter(|event| event.get("deadline").is_some())
        .filter_map(|event| Some((text(event, "task")?, text(event, "deadline"))))
        .collect()
}

/// Every date the task was given, oldest first. The outer None: the first one is not on record.
fn dates(task: &Task, me: &str, journal: &mut Option<Began>) -> Option<Vec<Given>> {
    let mine = |by: &str| by.is_empty() || by == me;
    let mut later = Vec::new();
    for entry in &task.history {
        let due = match entry.what.strip_prefix("deadline set to ") {
            Some(to) => Some(util::parse_iso(to).ok()?),
            None if entry.what == "deadline removed" => None,
            None => continue,
        };
        later.push(Given {
            at: util::parse_iso(&entry.at).ok()?,
            due,
            mine: mine(&entry.by),
        });
    }
    let first = if later.is_empty() {
        task.deadline.clone()
    } else {
        // The record keeps the last date; the journal has the one before the first change.
        journal.get_or_insert_with(began).get(&task.id)?.clone()
    };
    if let Some(first) = first {
        let by = task.history.first().map_or("", |entry| entry.by.as_str());
        later.insert(
            0,
            Given {
                at: util::parse_iso(&task.created).ok()?,
                due: Some(util::parse_iso(&first).ok()?),
                mine: mine(by),
            },
        );
    }
    Some(later)
}

/// The first date somebody gave this very task: when, for when, and what became of it.
type First = (Moment, Moment, Vec<(Moment, Option<Moment>)>);

fn first(
    task: &Task,
    all: &HashMap<&str, &Task>,
    me: &str,
    journal: &mut Option<Began>,
) -> std::result::Result<First, Out> {
    let mut given = dates(task, me, journal).ok_or(Out::Lost)?;
    // A fork takes over the date of the task it came from: nobody estimated it.
    let parent = task.parent.as_deref().and_then(|id| all.get(id));
    if let (Some(parent), Some(one)) = (
        parent,
        given
            .first()
            .filter(|one| util::iso(one.at) == task.created),
    ) {
        let known = dates(parent, me, journal).unwrap_or_default();
        if known.iter().any(|date| date.due == one.due) || tasks::deadline_of(parent) == one.due {
            given.remove(0);
        }
    }
    let at = given
        .iter()
        .position(|one| one.mine && one.due.is_some())
        .ok_or(Out::NoDate)?;
    let due = given[at].due.ok_or(Out::NoDate)?;
    Ok((
        given[at].at,
        due,
        given[at + 1..]
            .iter()
            .map(|one| (one.at, one.due))
            .collect(),
    ))
}

fn plan(
    task: &Task,
    all: &HashMap<&str, &Task>,
    me: &str,
    journal: &mut Option<Began>,
) -> std::result::Result<Plan, Out> {
    if !lifecycle::is_work(task) || fundamentals::is_incident(task) {
        return Err(Out::Other);
    }
    let (given, due, moves) = first(task, all, me, journal)?;
    let time = |text: Option<&str>| {
        text.and_then(|text| util::parse_iso(text).ok())
            .ok_or(Out::Clock)
    };
    let closed = time(task.closed.as_deref())?;
    let created = time(Some(&task.created))?;
    if closed <= created || closed > util::now() || moves.iter().any(|(at, _)| *at < given) {
        return Err(Out::Clock);
    }
    let from = task
        .started
        .as_deref()
        .and_then(|text| util::parse_iso(text).ok())
        .unwrap_or(created);
    if due <= given || closed <= given || given - from > closed - given {
        return Err(Out::Late);
    }
    Ok(Plan {
        task: task.clone(),
        given,
        due,
        closed,
        moves,
    })
}

/// Whether the time of this plan is already in that of the task it was split from.
fn inside(plan: &Plan, all: &HashMap<&str, &Task>, counted: &BTreeSet<String>) -> bool {
    let mut seen = BTreeSet::new();
    let mut above = plan.task.parent.as_deref();
    while let Some(parent) = above
        .filter(|id| seen.insert(*id))
        .and_then(|id| all.get(id))
    {
        let end = parent
            .closed
            .as_deref()
            .and_then(|at| util::parse_iso(at).ok());
        if counted.contains(&parent.id) && end.is_some_and(|end| end > plan.given) {
            return true;
        }
        above = parent.parent.as_deref();
    }
    false
}

fn read(days: i64) -> Result<Found> {
    if days < 1 {
        bail!("--days is one or more");
    }
    let me = tasks::me()?;
    let now = util::now();
    let since = TimeDelta::try_days(days)
        .and_then(|back| now.checked_sub_signed(back))
        .unwrap_or(Moment::MIN_UTC);
    let every = tasks::all_tasks()?;
    let all: HashMap<&str, &Task> = every.iter().map(|task| (task.id.as_str(), task)).collect();
    let mut journal = None;
    let mut found = Found::default();
    for task in every.iter().filter(|task| task.owner == me) {
        if tasks::OPEN_STATES.contains(&task.state.as_str()) {
            let work = lifecycle::is_work(task) && !fundamentals::is_incident(task);
            found.overdue += usize::from(
                work && first(task, &all, &me, &mut journal).is_ok_and(|(_, due, _)| due < now),
            );
            continue;
        }
        // A close whose time cannot be read is counted as one, not passed over.
        let closed = task
            .closed
            .as_deref()
            .and_then(|at| util::parse_iso(at).ok());
        if closed.is_some_and(|at| at < since) {
            continue;
        }
        if task.state == "cancelled" {
            found.cancelled += 1;
            continue;
        }
        match plan(task, &all, &me, &mut journal) {
            Ok(plan) => found.plans.push(plan),
            Err(out) => found.out.push(out),
        }
    }
    let counted: BTreeSet<String> = found
        .plans
        .iter()
        .map(|plan| plan.task.id.clone())
        .collect();
    let before = found.plans.len();
    found.plans.retain(|plan| !inside(plan, &all, &counted));
    found
        .out
        .extend(std::iter::repeat_n(Out::Part, before - found.plans.len()));
    Ok(found)
}

/// The median and the middle half. A few extreme tasks do not move them.
fn spread(plans: &[Plan]) -> (f64, f64, f64) {
    let mut times: Vec<f64> = plans.iter().map(Plan::times).collect();
    times.sort_by(f64::total_cmp);
    let at = |share: f64| {
        let place = share * (times.len() - 1) as f64;
        let (low, high) = (times[place.floor() as usize], times[place.ceil() as usize]);
        low + (high - low) * place.fract()
    };
    (at(0.25), at(0.5), at(0.75))
}

fn shown(times: f64) -> String {
    match times {
        small if small < 0.1 => "under 0.1".to_string(),
        large if large >= 10.0 => format!("{large:.0}"),
        _ => format!("{times:.1}"),
    }
}

/// Text from a record, on one line and without what could move the cursor.
fn plain(text: &str, limit: usize) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    util::one_line(&text, limit)
}

/// How long the task stood in one of these states since `from`.
fn stood(plan: &Plan, states: &[&str]) -> TimeDelta {
    let mut total = TimeDelta::zero();
    let mut since: Option<Moment> = None;
    let ends = [(plan.closed, "done")];
    let changes = plan.task.history.iter().filter_map(|entry| {
        let state = match entry.what.split_once(" -> ") {
            Some((from, to)) if tasks::STATES.contains(&from) => to.split(':').next().unwrap_or(to),
            _ if entry.what.starts_with("paused: ") => "paused",
            _ => return None,
        };
        tasks::STATES
            .contains(&state)
            .then_some((util::parse_iso(&entry.at).ok()?, state))
    });
    for (at, state) in changes.chain(ends) {
        let at = at.clamp(plan.given, plan.closed);
        if let Some(start) = since.take() {
            total += (at - start).max(TimeDelta::zero());
        }
        since = states.contains(&state).then_some(at);
    }
    total
}

/// What the record holds that may have to do with the time a task took.
fn recorded(plan: &Plan) -> String {
    let task = &plan.task;
    let mut found = Vec::new();
    let zero = TimeDelta::zero();
    let waited = asks::waiting(&task.id, Some(plan.closed)).unwrap_or(zero);
    for (long, what) in [
        (waited, "waited on others"),
        (stood(plan, &["blocked"]), "blocked"),
        (stood(plan, &["paused", "cancelled"]), "set aside"),
    ] {
        if long > zero {
            found.push(format!("{} {}", what, util::human_delta(long)));
        }
    }
    let after = |at: &str| util::parse_iso(at).is_ok_and(|at| at > plan.given);
    let changed = requirements::changes(task)
        .iter()
        .filter(|message| after(&message.at))
        .count();
    let added = task
        .history
        .iter()
        .filter(|entry| entry.what.starts_with("dod.add ") && after(&entry.at))
        .count();
    let runs: Vec<Value> = crate::claims::projects(task)
        .iter()
        .flat_map(|project| evidence::entries(project, 0, &task.id))
        .collect();
    let failed = runs
        .iter()
        .filter(|row| row.get("exit_code").and_then(Value::as_i64) != Some(0))
        .count();
    for (many, what) in [
        (changed, "change(s) in what was asked"),
        (added, "acceptance item(s) added"),
        (failed, "failed run(s)"),
    ] {
        if many > 0 {
            found.push(format!("{many} {what}"));
        }
    }
    if let Some(at) = plan.moved() {
        let (by, side) = if at <= plan.due {
            (plan.due - at, "before")
        } else {
            (at - plan.due, "after")
        };
        found.push(format!(
            "date changed {} {} it passed",
            util::human_delta(by),
            side
        ));
    }
    if found.is_empty() {
        "nothing on record says why".to_string()
    } else {
        format!("on record: {}", found.join(", "))
    }
}

fn furthest(plans: &[Plan]) -> Vec<String> {
    let mut sorted: Vec<&Plan> = plans.iter().collect();
    sorted.sort_by(|a, b| b.times().total_cmp(&a.times()));
    let line = |plan: &Plan| {
        format!(
            "- {} times: {} ({}), planned {}, took {}",
            shown(plan.times()),
            plain(&plan.task.title, 80),
            plain(&plan.task.id, 80),
            util::human_delta(plan.due - plan.given),
            util::human_delta(plan.closed - plan.given),
        )
    };
    let over = sorted
        .iter()
        .filter(|plan| plan.times() > 1.0)
        .take(3)
        .map(|plan| format!("{}; {}", line(plan), recorded(plan)));
    // What ended much sooner is also a date that was off.
    let under = sorted
        .iter()
        .rev()
        .filter(|plan| plan.times() < 0.5)
        .take(2)
        .map(|plan| line(plan));
    over.chain(under).collect()
}

/// How a slip was said, for the tasks that ended after their first date.
fn said(plans: &[Plan]) -> Vec<String> {
    let (mut before, mut again, mut stuck, mut after, mut silent) = (0, 0, 0, 0, 0);
    for plan in plans.iter().filter(|plan| plan.closed > plan.due) {
        let ahead =
            |at: &str| util::parse_iso(at).is_ok_and(|at| at >= plan.given && at <= plan.due);
        let asked = || {
            asks::load(&plan.task.id)
                .unwrap_or_default()
                .iter()
                .any(|ask| ask.sent.as_ref().is_some_and(|sent| ahead(&sent.at)))
        };
        let blocked = || {
            plan.task
                .history
                .iter()
                .any(|entry| entry.what.contains(" -> blocked: ") && ahead(&entry.at))
        };
        match plan.moved() {
            Some(at) if at <= plan.due => {
                before += 1;
                let last = plan.moves.iter().rev().find_map(|(_, to)| *to);
                again += usize::from(last.is_some_and(|last| plan.closed > last));
            }
            _ if blocked() || asked() => stuck += 1,
            Some(_) => after += 1,
            None => silent += 1,
        }
    }
    let late = before + stuck + after + silent;
    if late == 0 {
        return Vec::new();
    }
    let mut lines = vec![format!("\n## The {late} that ended after their first date")];
    let missed = if again > 0 {
        format!("; {again} of them ended after the new date too")
    } else {
        String::new()
    };
    for (many, what) in [
        (before, format!("the date was changed before it passed{missed}")),
        (stuck, "blocked, or something asked of others, before the date; whether that said the date was at risk is not recorded".to_string()),
        (after, "the date was changed only after it had passed".to_string()),
        (silent, "nothing on record. It may have been said in the chat, which harness does not read".to_string()),
    ] {
        if many > 0 {
            lines.push(format!("- {many}: {what}"));
        }
    }
    lines
}

/// The page of `harness estimate`.
pub fn page(days: i64) -> Result<String> {
    let found = read(days)?;
    let plans = &found.plans;
    let mut lines = vec![
        format!("# What your dates came to, last {days} days"),
        "For you alone. What happened, not why, and no measure of how good you are: tasks differ."
            .to_string(),
        String::new(),
    ];
    if plans.len() < FEW {
        lines.push(format!(
            "Too few for a typical value: {} finished with a date you gave, and it takes {FEW}.",
            plans.len()
        ));
    } else {
        let (low, middle, high) = spread(plans);
        lines.push(format!(
            "Typical: {} times as long as planned; the middle half {} to {}, over {} tasks.",
            shown(middle),
            shown(low),
            shown(high),
            plans.len()
        ));
    }
    if !plans.is_empty() {
        let held = plans.iter().filter(|plan| plan.closed <= plan.due).count();
        lines.push(format!(
            "{held} of {} ended by the first date they were given.",
            plans.len()
        ));
        lines.push("Counted from when the date was given to the close, nights, waits and pauses included. Time worked is not recorded per task.".to_string());
        let far = furthest(plans);
        if !far.is_empty() {
            lines.push("\n## Furthest off".to_string());
            lines.extend(far);
        }
        lines.extend(said(plans));
    }
    let mut apart: Vec<String> = Vec::new();
    if found.overdue > 0 {
        apart.push(format!(
            "- {} still open past the first date: not in the numbers, which look better for it",
            found.overdue
        ));
    }
    apart.extend(OUTS.iter().filter_map(|(out, why)| {
        let many = found.out.iter().filter(|one| *one == out).count();
        (many > 0).then(|| format!("- {many} {why}"))
    }));
    if found.cancelled > 0 {
        apart.push(format!("- {} cancelled", found.cancelled));
    }
    if !apart.is_empty() {
        lines.push("\n## Not counted".to_string());
        lines.extend(apart);
    }
    Ok(lines.join("\n"))
}

/// What the finished plans came to, for a page that is about something else. None while they are too few.
pub fn reading() -> Option<String> {
    let plans = read(DAYS).ok()?.plans;
    (plans.len() >= FEW).then(|| {
        let (low, middle, high) = spread(&plans);
        format!(
            "your last {} dated tasks took {} times as long as planned, the middle half {} to {}",
            plans.len(),
            shown(middle),
            shown(low),
            shown(high)
        )
    })
}

/// One line for a date just given, when the last ones clearly and mostly ran over. Never a reason to fail.
pub fn hint() -> Option<String> {
    let plans = read(DAYS).ok()?.plans;
    if plans.len() < MANY {
        return None;
    }
    let (low, middle, high) = spread(&plans);
    (low >= OVER).then(|| {
        format!(
            "Your last {} plans took about {} times as long ({} to {}): `harness estimate`",
            plans.len(),
            shown(middle),
            shown(low),
            shown(high)
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use std::path::PathBuf;

    /// A scratch home with its own clock, counted in hours from one moment.
    struct World {
        home: Home,
        repo: PathBuf,
    }

    impl World {
        fn new(prefix: &str) -> Self {
            let home = Home::new(prefix);
            let repo = home.dir.path().join("repo");
            crate::testutil::repository(&repo);
            let mut world = Self { home, repo };
            world.at(0.0);
            world
        }

        fn at(&mut self, hours: f64) {
            let start = util::parse_iso("2026-03-01T00:00:00Z").unwrap();
            self.home.set_more(
                "HARNESS_NOW",
                &util::iso(start + TimeDelta::seconds((hours * 3600.0) as i64)),
            );
        }

        fn new_task(&self, title: &str, due: &str) -> Task {
            tasks::create(
                &self.repo,
                Some(&self.repo),
                title,
                "",
                due,
                None,
                true,
                &[],
                &[],
                &[],
                Some(false),
            )
            .unwrap()
        }

        fn close(&self, task: &Task) {
            tasks::set_state(&mut tasks::load(&task.id).unwrap(), "done", "", None).unwrap();
        }

        /// A task given `planned` hours at `start` that took `took`.
        fn ran(&mut self, title: &str, start: f64, planned: f64, took: f64) -> Task {
            self.at(start);
            let task = self.new_task(title, &format!("{}m", planned * 60.0));
            self.at(start + took);
            self.close(&task);
            task
        }
    }

    fn due(task: &Task, to: Option<&str>) {
        let mut task = tasks::load(&task.id).unwrap();
        let (what, value) = match to {
            Some(to) => {
                let at = util::iso(util::parse_when(to, None).unwrap());
                (format!("deadline set to {at}"), Value::from(at))
            }
            None => ("deadline removed".to_string(), Value::Null),
        };
        tasks::amend(&mut task, &what, &[("deadline", value)]).unwrap();
    }

    #[test]
    fn the_typical_value_is_the_median_and_one_runaway_does_not_move_it() {
        let mut world = World::new("estimate-median-");
        assert!(page(DAYS)
            .unwrap()
            .contains("Too few for a typical value: 0 finished"));
        assert!(page(0).is_err() && page(i64::MAX).is_ok());
        for (index, took) in [2.0, 3.0, 4.0, 5.0].iter().enumerate() {
            world.ran(&format!("Piece {index}"), 100.0 * index as f64, 2.0, *took);
        }
        let few = page(DAYS).unwrap();
        assert!(
            few.contains(
                "Too few for a typical value: 4 finished with a date you gave, and it takes 5"
            ) && !few.contains("Typical"),
            "{few}"
        );
        world.ran("Runaway\u{1b}[2J\nof all", 500.0, 2.0, 400.0);
        let text = page(DAYS).unwrap();
        // 1, 1.5, 2, 2.5 and 200 times.
        assert!(
            text.contains(
                "Typical: 2.0 times as long as planned; the middle half 1.5 to 2.5, over 5 tasks."
            ),
            "{text}"
        );
        assert!(text.contains("1 of 5 ended by the first date"), "{text}");
        assert!(
            text.contains("- 200 times: Runaway [2J of all (") && !text.contains('\u{1b}'),
            "{text}"
        );
        assert!(
            text.contains("planned 2h, took 16d16h; nothing on record says why"),
            "{text}"
        );
        let short = page(1).unwrap();
        assert!(
            short.contains(": 1 finished") && short.contains("Runaway") && !short.contains("Piece"),
            "{short}"
        );
    }

    #[test]
    fn only_a_clear_and_consistent_overrun_is_said_when_a_date_is_given() {
        let mut world = World::new("estimate-hint-");
        for index in 0..7 {
            world.ran(&format!("Slow {index}"), 10.0 * index as f64, 1.0, 1.8);
        }
        assert_eq!(hint(), None, "seven are too few");
        world.ran("Slow 7", 80.0, 1.0, 1.8);
        assert_eq!(
            hint().unwrap(),
            "Your last 8 plans took about 1.8 times as long (1.8 to 1.8): `harness estimate`"
        );
        // A third on time: no longer consistent.
        for index in 0..4 {
            world.ran(
                &format!("Quick {index}"),
                100.0 + 10.0 * index as f64,
                2.0,
                1.0,
            );
        }
        assert_eq!(hint(), None);
        // The old ones fall out of the period.
        world.at(24.0 * 200.0);
        assert!(page(DAYS)
            .unwrap()
            .contains("Too few for a typical value: 0 finished"));
    }

    #[test]
    fn sooner_than_planned_says_nothing_at_a_new_date() {
        let mut world = World::new("estimate-early-");
        for index in 0..9 {
            world.ran(&format!("Early {index}"), 10.0 * index as f64, 8.0, 1.0);
        }
        assert_eq!(hint(), None);
        assert!(page(DAYS).unwrap().contains("- 0.1 times: Early"));
    }

    #[test]
    fn how_a_late_date_was_said_is_read_from_the_record() {
        let mut world = World::new("estimate-said-");
        let mut late = |title: &str, start: f64, change: &dyn Fn(&mut World, &Task)| {
            world.at(start);
            let task = world.new_task(title, "10h");
            change(&mut world, &task);
            world.at(start + 30.0);
            world.close(&task);
        };
        late("Said nothing", 0.0, &|_, _| {});
        late("Moved in time", 100.0, &|world, task| {
            world.at(106.0);
            due(task, Some("30h"));
        });
        late("Moved, and late again", 200.0, &|world, task| {
            world.at(206.0);
            due(task, Some("6h"));
        });
        late("Moved afterwards", 300.0, &|world, task| {
            world.at(312.0);
            due(task, Some("30h"));
        });
        late("Date taken away", 400.0, &|world, task| {
            world.at(401.0);
            due(task, None);
        });
        late("Blocked", 500.0, &|world, task| {
            world.at(504.0);
            tasks::block(
                &mut tasks::load(&task.id).unwrap(),
                "no account",
                "an account",
            )
            .unwrap();
        });
        // Earlier than first said is no bad news.
        late("Pulled in", 600.0, &|world, task| {
            world.at(601.0);
            due(task, Some("2h"));
        });
        let text = page(DAYS).unwrap();
        for line in [
            "Typical: 3.0 times as long as planned; the middle half 3.0 to 3.0, over 7 tasks.",
            "## The 7 that ended after their first date",
            "- 3: the date was changed before it passed; 1 of them ended after the new date too",
            "- 1: blocked, or something asked of others, before the date; whether that said",
            "- 1: the date was changed only after it had passed",
            "- 2: nothing on record. It may have been said in the chat, which harness does not read",
        ] {
            assert!(text.contains(line), "missing: {line}\n{text}");
        }
    }

    #[test]
    fn what_a_task_ran_into_is_named_from_its_record() {
        let mut world = World::new("estimate-why-");
        world.at(0.0);
        let task = world.new_task("Refund", "10h");
        let load = || tasks::load(&task.id).unwrap();
        world.at(2.0);
        tasks::set_state(&mut load(), "active", "", None).unwrap();
        tasks::dod_add(&mut load(), "Cash first", "", &[]).unwrap();
        let ask = asks::add(&task.id, "an account", "the bank", "", "", None).unwrap();
        asks::send(&task.id, &ask.id, "human", "", "").unwrap();
        tasks::block(&mut load(), "no account", "an account").unwrap();
        world.at(8.0);
        due(&task, Some("3d"));
        asks::answer(&task.id, &ask.id, "here it is").unwrap();
        tasks::set_state(&mut load(), "active", "unblocked", None).unwrap();
        world.at(9.0);
        // Cancelled, and taken up again later.
        tasks::set_state(&mut load(), "cancelled", "", None).unwrap();
        world.at(12.0);
        tasks::set_state(&mut load(), "paused", "taken up again — yes", None).unwrap();
        world.at(14.0);
        tasks::set_state(&mut load(), "active", "", None).unwrap();
        world.at(20.0);
        world.close(&task);
        let text = page(DAYS).unwrap();
        let line = "planned 10h, took 20h; on record: waited on others 6h, blocked 6h, set aside 5h, 1 acceptance item(s) added, date changed 2h before it passed";
        assert!(text.contains(line), "{text}");
        assert!(!text.contains("the bank"), "nobody is named: {text}");
    }

    #[test]
    fn what_is_no_plan_is_counted_apart() {
        let mut world = World::new("estimate-apart-");
        world.ran("Plain", 0.0, 10.0, 10.0);
        // No date at all; a date given after most of the work, after the end, and one already past.
        world.at(20.0);
        let (undated, late, after) = (
            world.new_task("Undated", ""),
            world.new_task("Dated late", ""),
            world.new_task("Dated after", ""),
        );
        let past = world.new_task("Dated in the past", "2026-02-01T00:00:00Z");
        world.at(28.0);
        due(&late, Some("5h"));
        world.at(30.0);
        for task in [&undated, &late, &after, &past] {
            world.close(task);
        }
        world.at(31.0);
        due(&after, Some("5h"));
        // Not work, or a date nobody chose.
        world.ran("Watch: complaints", 40.0, 10.0, 10.0);
        let fire = world.ran("Refunds fail", 40.0, 0.5, 5.0);
        tasks::amend(
            &mut tasks::load(&fire.id).unwrap(),
            "severity",
            &[("severity", "incident".into())],
        )
        .unwrap();
        // A clock set back: closed before it was made.
        world.at(60.0);
        let back = world.new_task("Back in time", "5h");
        world.at(55.0);
        world.close(&back);
        world.at(61.0);
        let gone = world.new_task("Given up", "5h");
        tasks::set_state(&mut tasks::load(&gone.id).unwrap(), "cancelled", "", None).unwrap();
        world.new_task("Still open", "2h");
        world.at(70.0);
        let text = page(DAYS).unwrap();
        for line in [
            "Too few for a typical value: 1 finished",
            "- 1 still open past the first date",
            "- 1 had no date that you gave",
            "- 3 got their date when more than half",
            "- 2 are incidents, looks",
            "- 1 carry times that do not add up",
            "- 1 cancelled",
        ] {
            assert!(text.contains(line), "missing: {line}\n{text}");
        }
    }

    #[test]
    fn a_part_is_not_counted_beside_its_whole_and_an_inherited_date_is_no_plan() {
        let mut world = World::new("estimate-parts-");
        let mut whole = world.new_task("Whole", "20h");
        let mut fork = |title: &str, due: &str| {
            tasks::fork(
                &mut whole,
                title,
                "",
                due,
                None,
                true,
                &[],
                &[],
                Some(false),
            )
            .unwrap()
        };
        let (own, same) = (fork("Own date", "5h"), fork("Same date", ""));
        world.at(10.0);
        world.close(&own);
        world.close(&same);
        let text = page(DAYS).unwrap();
        // The whole is still open: the part with a date of its own stands for itself.
        assert!(
            text.contains(": 1 finished")
                && text.contains("2.0 times: Own date")
                && text.contains("- 1 had no date that you gave"),
            "{text}"
        );
        world.at(30.0);
        world.close(&whole);
        let text = page(DAYS).unwrap();
        assert!(
            text.contains(": 1 finished")
                && text.contains("1.5 times: Whole")
                && text.contains("- 1 are parts"),
            "{text}"
        );
        assert!(!text.contains("Own date"), "{text}");
    }

    #[test]
    fn the_first_date_is_the_plan_in_any_zone_and_only_your_own_tasks_count() {
        let mut world = World::new("estimate-first-");
        world.at(0.0);
        let task = world.new_task("Zoned", "2026-03-01T18:00:00+08:00"); // ten hours from now
        let theirs = world.new_task("Somebody else's", "10h");
        let mut other = tasks::load(&theirs.id).unwrap();
        other.owner = "bob".into();
        tasks::save(&mut other).unwrap();
        world.at(5.0);
        due(&task, Some("5d"));
        world.at(20.0);
        world.close(&task);
        world.close(&theirs);
        let text = page(DAYS).unwrap();
        assert!(
            text.contains("- 2.0 times: Zoned") && text.contains("planned 10h, took 20h"),
            "{text}"
        );
        assert!(!text.contains("Somebody"), "{text}");
        // Without the journal the first date is not known, and it is not guessed.
        std::fs::remove_dir_all(world.home.engineer().join("journal")).unwrap();
        let text = page(DAYS).unwrap();
        assert!(
            text.contains(": 0 finished")
                && text.contains("- 1 had their date changed, and the first one is not on record"),
            "{text}"
        );
    }
}
