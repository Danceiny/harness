//! What may be picked up automatically, separate from what must still be accounted for.
//! A queue decision never signs off a task, changes its deadline or grants authority.
use super::*;
use crate::util::Moment;

pub(crate) struct Queue {
    now: Moment,
    ledger: Option<Ledger>,
    // Load the material at most once per queue, and only for explicit decisions.
    inputs: std::cell::OnceCell<Option<Inputs>>,
}

#[derive(Debug, PartialEq)]
enum Action {
    Execute,
    Review,
    Plan,
    Wait(String),
    Observe,
    Confirm,
    Shared(String),
    Blocked,
}

impl Action {
    fn name(&self) -> &'static str {
        match self {
            Self::Execute => "execute",
            Self::Review => "review",
            Self::Plan => "plan",
            Self::Wait(_) => "wait",
            Self::Observe => "observe",
            Self::Confirm => "confirm",
            Self::Shared(_) => "shared",
            Self::Blocked => "blocked",
        }
    }
}

// Older tasks have no structured scope. Only explicit restrictions count, never a
// title like "implement the planning feature" or a deadline on ordinary work.
fn planning_only(t: &Task) -> bool {
    std::iter::once(&t.title)
        .chain(std::iter::once(&t.goal))
        .chain(t.dod.iter().map(|item| &item.text))
        .any(|text| {
            let lower = text.to_ascii_lowercase();
            [
                "仅规划",
                "只规划",
                "仅讨论",
                "只讨论",
                "仅做规划",
                "planning only",
                "discussion only",
                "do not implement",
            ]
            .iter()
            .any(|phrase| lower.contains(phrase))
        })
}

fn observation(until: Option<Moment>, now: Moment) -> Action {
    match until {
        Some(time) if time > now => Action::Wait(util::iso(time)),
        Some(_) => Action::Observe,
        None => Action::Confirm,
    }
}

fn original(t: &Task, now: Moment) -> Action {
    if t.hold.is_some() || t.blocked.is_some() || t.state == "blocked" {
        return Action::Blocked;
    }
    if !t.dod.is_empty() && t.dod.iter().all(|item| item.status == "attested") {
        return Action::Review;
    }
    if planning_only(t) {
        return Action::Plan;
    }
    if t.rest.get("observe_at_deadline") == Some(&Value::Bool(true))
        || t.title.starts_with(crate::fundamentals::WATCH)
    {
        return observation(tasks::deadline_of(t), now);
    }
    Action::Execute
}

impl Queue {
    pub(crate) fn load(now: Moment) -> Self {
        Self {
            now,
            ledger: read().ok(),
            inputs: Default::default(),
        }
    }

    fn independent(&self, t: &Task, all: &[Task]) -> Action {
        let Some(l) = &self.ledger else {
            return Action::Confirm;
        };
        if !tasks::waiting_for(t, all).is_empty() {
            return Action::Blocked;
        }
        let original = original(t, self.now);
        let Some(op) = l
            .operations
            .iter()
            .rev()
            .find(|op| op.active && op.kind == "queue" && op.tasks.contains(&t.id))
        else {
            return original;
        };
        // Even if a stale decision said to wait, don't infer permission to execute.
        if !self
            .inputs
            .get_or_init(|| Inputs::new().ok())
            .as_ref()
            .is_some_and(|i| i.current(op))
        {
            return Action::Confirm;
        }
        match op.scope.as_str() {
            "wait"
                if matches!(
                    original,
                    Action::Execute | Action::Observe | Action::Wait(_)
                ) =>
            {
                // A later observation may defer a watch, never shorten its original window.
                let Ok(until) = util::parse_iso(&op.text) else {
                    return Action::Confirm;
                };
                if matches!(original, Action::Wait(_))
                    && tasks::deadline_of(t).is_some_and(|d| d > until)
                {
                    return original;
                }
                observation(Some(until), self.now)
            }
            "review" if original != Action::Blocked => Action::Review,
            "plan" if original != Action::Blocked => Action::Plan,
            "confirm" => Action::Confirm,
            "wait" | "review" | "plan" => original,
            _ => Action::Confirm,
        }
    }

    pub(super) fn can_lead(&self, t: &Task, all: &[Task]) -> bool {
        matches!(self.independent(t, all), Action::Execute | Action::Observe)
    }

    fn action(&self, t: &Task, all: &[Task]) -> Action {
        let own = self.independent(t, all);
        if !matches!(own, Action::Execute | Action::Observe) {
            return own;
        }
        if matches!(t.state.as_str(), "queued" | "paused") && dispatch::claimed(&t.id) {
            return Action::Blocked;
        }
        if let Some(op) = self
            .ledger
            .as_ref()
            .and_then(|l| dispatch::relation(l, &t.id))
        {
            match dispatch::leader(op, all, self) {
                Ok(Some(id)) if id != t.id => return Action::Shared(id),
                Ok(Some(_)) => {}
                _ => return Action::Blocked,
            }
        }
        own
    }

    // Share the same execution edge with the board, history and dispatcher.
    pub(crate) fn shared_edges(&self, all: &[Task]) -> std::collections::HashMap<String, String> {
        let mut edges = std::collections::HashMap::new();
        let Some(ledger) = &self.ledger else {
            return edges;
        };
        for op in ledger
            .operations
            .iter()
            .filter(|op| op.active && op.kind == "merge")
        {
            for t in all.iter().filter(|t| {
                op.tasks.contains(&t.id)
                    && matches!(t.state.as_str(), "queued" | "paused" | "active")
            }) {
                if let Action::Shared(id) = self.action(t, all) {
                    edges.insert(t.id.clone(), id);
                }
            }
        }
        edges
    }

    pub(crate) fn eligible(&self, t: &Task, all: &[Task]) -> bool {
        t.archived_into.is_empty()
            && matches!(t.state.as_str(), "queued" | "paused")
            && (crate::priority::legacy_mode() || tasks::priority(t, Some(self.now)) != "P3")
            && matches!(self.action(t, all), Action::Execute | Action::Observe)
    }

    pub(crate) fn annotate(&self, t: &Task, all: &[Task], row: &mut Value) {
        if !matches!(t.state.as_str(), "queued" | "paused" | "active") {
            return;
        }
        let what = self.action(t, all);
        if t.state == "active" && what == Action::Execute {
            return;
        }
        row["queue_action"] = json!(what.name());
        match what {
            Action::Wait(until) => row["queue_until"] = json!(until),
            Action::Shared(id) => row["queue_leader"] = json!(id),
            _ => {}
        }
    }

    // Count each original once. Only execute and observe contribute to picks.
    pub(super) fn counts(&self, all: &[Task]) -> BTreeMap<&'static str, usize> {
        let mut counts = BTreeMap::new();
        for task in all
            .iter()
            .filter(|t| matches!(t.state.as_str(), "queued" | "paused"))
        {
            *counts.entry(self.action(task, all).name()).or_default() += 1;
        }
        counts
    }

    pub(crate) fn note(&self, t: &Task, all: &[Task]) -> Option<String> {
        if !matches!(t.state.as_str(), "queued" | "paused" | "active") {
            return None;
        }
        match self.action(t, all) {
            Action::Execute | Action::Blocked => None,
            Action::Review => Some("review outstanding acceptance before repeating work".into()),
            Action::Plan => Some("planning only".into()),
            Action::Wait(until) => Some(format!("observe no earlier than {until}")),
            Action::Observe => Some("observation due".into()),
            Action::Confirm => Some("confirm the remaining work".into()),
            Action::Shared(id) => Some(format!("shares execution with {id}")),
        }
    }
}

// Background launchers must recheck after selection. An explicit manual focus
// remains available for an engineer to inspect, correct or close an old record.
pub(super) fn check_worker(t: &Task) -> Result<()> {
    t.require_unarchived()?;
    if matches!(t.state.as_str(), "queued" | "paused" | "active") {
        let queue = Queue::load(util::now());
        let all = tasks::all_tasks()?;
        let action = queue.action(t, &all);
        if !matches!(action, Action::Execute | Action::Observe) {
            bail!(
                "{}: queue action is {}, inspect the original before launching work",
                t.id,
                action.name()
            )
        }
    }
    Ok(())
}

pub(super) fn decide(l: &Ledger, t: &Task, op: &mut Operation, r: &Value) -> Result<()> {
    if !matches!(t.state.as_str(), "queued" | "paused") || t.hold.is_some() || t.blocked.is_some() {
        bail!("queue review requires a queued or resumable item")
    }
    if l.operations
        .iter()
        .any(|o| o.active && o.kind == "queue" && o.tasks.contains(&t.id))
    {
        bail!("undo the previous queue decision before changing it")
    }
    if dispatch::occupied(t)? {
        bail!("coordinate with the active worker before changing the queue")
    }
    op.scope = field(r, "scope")?.to_owned();
    match op.scope.as_str() {
        "wait" => op.text = util::iso(util::parse_iso(field(r, "until")?)?),
        "plan" | "confirm" | "review" if r["until"].is_null() => {}
        _ => bail!("choose review, plan, confirm or wait with an ISO timestamp"),
    }
    Ok(())
}
