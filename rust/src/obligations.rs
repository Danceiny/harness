//! A responsibility belongs to a processing cycle. Answering an inbox message, ending a turn,
//! or reaching an observation deadline is not by itself evidence of fulfillment.
//! Stored on the task so that its revision and the acceptance decision share the task lock.

use crate::tasks::{self, Task};
use crate::util::{self, HarnessError, Result};
use crate::{bail, cli::Args, commands, cycle, evidence, inbox};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Basis {
    source: String,
    scope: String,
    observation: String,
    method: String,
}

impl Basis {
    fn check(&self, task: &Task, since: &str) -> Result<()> {
        for (label, value) in [
            ("source", &self.source),
            ("scope", &self.scope),
            ("observation", &self.observation),
            ("method", &self.method),
        ] {
            required(label, value)?;
        }
        // External reports are reviewed by the engineer. A harness reference additionally
        // has a local integrity and ownership check. A failed run can explain a failure.
        if self.source.trim().starts_with("E-") {
            let project = crate::paths::Project::new(tasks::task_root(task));
            let run = evidence::load_intact(&project, self.source.trim())?;
            if run.task != task.id || util::parse_iso(&run.started)? < util::parse_iso(since)? {
                bail!("{} is not evidence from this task and cycle", self.source);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
enum State {
    Open,
    Waiting {
        condition: String,
        who: Option<String>,
        until: Option<String>,
        checkpoint: String,
    },
    Satisfied {
        conclusion: String,
        evidence: Basis,
    },
    Withdrawn {
        decision: String,
        reason: String,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Obligation {
    id: String,
    source: String,
    goal: String,
    cycle: u64,
    created: String,
    #[serde(flatten)]
    state: State,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    request_id: String,
    cycle: u64,
    responsibility_rev: u64,
    changes: Vec<Change>,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Change {
    Add {
        source: String,
        goal: String,
    },
    Wait {
        id: String,
        condition: String,
        who: Option<String>,
        until: Option<String>,
        checkpoint: String,
    },
    Satisfy {
        id: String,
        conclusion: String,
        evidence: Basis,
    },
    Withdraw {
        id: String,
        decision: String,
        reason: String,
    },
}

fn required(name: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() {
        bail!("missing obligation {name}");
    }
    Ok(())
}

pub(crate) fn revision(task: &Task) -> u64 {
    task.rest
        .get("responsibility_rev")
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

fn read(task: &Task) -> Result<Vec<Obligation>> {
    let Some(value) = task.rest.get("obligations") else {
        if task.rest.contains_key("responsibility_rev") {
            bail!("missing obligations for recorded responsibility revision");
        }
        return Ok(vec![]);
    };
    let rows: Vec<Obligation> = serde_json::from_value(value.clone())
        .map_err(|e| HarnessError::new(format!("invalid obligations: {e}")))?;
    if revision(task) == 0 || rows.is_empty() {
        bail!("invalid responsibility record");
    }
    for (i, item) in rows.iter().enumerate() {
        if item.cycle != cycle::number(task) || item.id != format!("O-{}", i + 1) {
            bail!("invalid cycle or obligation id: {}", item.id);
        }
        required("goal", &item.goal)?;
        required("source", &item.source)?;
    }
    Ok(rows)
}

fn write(task: &mut Task, rows: &[Obligation]) -> Result<()> {
    let next = revision(task)
        .checked_add(1)
        .ok_or_else(|| HarnessError::new("responsibility revision exhausted"))?;
    task.rest.insert("obligations".into(), json!(rows));
    task.rest.insert("responsibility_rev".into(), json!(next));
    Ok(())
}

fn append(rows: &mut Vec<Obligation>, cycle: u64, source: &str, goal: &str) -> Result<String> {
    required("source", source)?;
    required("goal", goal)?;
    if let Some(existing) = rows
        .iter()
        .find(|item| item.source == source && !matches!(item.state, State::Withdrawn { .. }))
    {
        if existing.goal != goal {
            bail!("conflicting obligation for {source}");
        }
        return Ok(existing.id.clone());
    }
    let id = format!("O-{}", rows.len() + 1);
    rows.push(Obligation {
        id: id.clone(),
        source: source.into(),
        goal: goal.into(),
        cycle,
        created: util::iso(util::now()),
        state: State::Open,
    });
    Ok(id)
}

/// Routing mutates the task in memory. The caller owns the single save for the route.
pub(crate) fn add(task: &mut Task, source: &str, goal: &str) -> Result<String> {
    task.require_unarchived()?;
    if !tasks::OPEN_STATES.contains(&task.state.as_str()) {
        bail!("cannot add a responsibility to a {} task", task.state);
    }
    let mut rows = read(task)?;
    let old = rows.len();
    let id = append(&mut rows, cycle::number(task), source, goal)?;
    if rows.len() != old {
        write(task, &rows)?;
    }
    Ok(id)
}

/// Only the router can transfer a responsibility after its destination is durable.
pub(crate) fn transfer(task: &mut Task, source: &str, reason: &str) -> Result<()> {
    task.require_unarchived()?;
    if !tasks::OPEN_STATES.contains(&task.state.as_str()) {
        bail!(
            "cannot transfer a responsibility from a {} task",
            task.state
        );
    }
    required("transfer reason", reason)?;
    let mut rows = read(task)?;
    if let Some(row) = rows.iter_mut().find(|row| {
        row.source == source && matches!(row.state, State::Open | State::Waiting { .. })
    }) {
        row.state = State::Withdrawn {
            decision: format!("transfer:{source}"),
            reason: reason.into(),
        };
        write(task, &rows)?;
    }
    Ok(())
}

/// The caller archives the previous rows and advances the cycle before calling this.
pub(crate) fn reopen(task: &mut Task, source: &str, why: &str) -> Result<()> {
    let mut rows = vec![];
    append(&mut rows, cycle::number(task), source, why)?;
    write(task, &rows)?;
    task.rest.remove("obligation_requests");
    Ok(())
}

fn wait_detail(
    condition: &str,
    who: Option<&str>,
    until: Option<&str>,
    checkpoint: &str,
) -> Result<String> {
    required("condition", condition)?;
    let next = util::parse_iso(checkpoint)?;
    if next <= util::now() {
        bail!("checkpoint {checkpoint} reached; review {condition}");
    }
    match (who, until) {
        (Some(person), None) => {
            required("who", person)?;
            Ok(format!(
                "waiting for {person}: {condition}; check {checkpoint}"
            ))
        }
        (None, Some(end)) => {
            if next > util::parse_iso(end)? {
                bail!("checkpoint must not follow observation deadline {end}");
            }
            Ok(format!(
                "observing until {end}: {condition}; check {checkpoint}"
            ))
        }
        _ => bail!("wait needs either who or until, and a checkpoint"),
    }
}

fn outstanding(task: &Task, row: &Obligation) -> Result<Option<String>> {
    match &row.state {
        State::Open => bail!("open: {}", row.goal),
        State::Waiting {
            condition,
            who,
            until,
            checkpoint,
        } => wait_detail(condition, who.as_deref(), until.as_deref(), checkpoint).map(Some),
        State::Satisfied {
            conclusion,
            evidence,
        } => {
            required("conclusion", conclusion)?;
            evidence.check(task, &row.created)?;
            Ok(None)
        }
        State::Withdrawn { decision, reason } => {
            required("decision", decision)?;
            required("reason", reason)?;
            Ok(None)
        }
    }
}

/// Any malformed record blocks closing. A valid future wait still blocks closing.
pub(crate) fn gaps(task: &Task) -> Vec<(String, String)> {
    match read(task) {
        Err(err) => vec![("invalid".into(), err.to_string())],
        Ok(rows) => rows
            .iter()
            .filter_map(|row| match outstanding(task, row) {
                Ok(None) => None,
                Ok(Some(why)) => Some((row.id.clone(), why)),
                Err(err) => Some((row.id.clone(), err.to_string())),
            })
            .collect(),
    }
}

/// Only the actual promise can release the matching stop check. A previous, fulfilled
/// commitment or a quotation in a different responsibility must not hide a new one.
pub(crate) fn promise_registered(task: &Task, text: &str) -> bool {
    fn normalize(s: &str) -> String {
        s.trim()
            .trim_matches(|c: char| c.is_ascii_punctuation() || "。！？；，".contains(c))
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }
    let target = normalize(text);
    !target.is_empty()
        && read(task).is_ok_and(|rows| {
            rows.iter().any(|row| {
                row.source.starts_with("promise:")
                    && matches!(row.state, State::Open | State::Waiting { .. })
                    && normalize(&row.goal) == target
            })
        })
}

/// Only a live, specific wait with no other unfulfilled obligation may release this turn.
pub(crate) fn waiting(task: &Task) -> bool {
    let Ok(rows) = read(task) else { return false };
    let mut any = false;
    for row in rows {
        match outstanding(task, &row) {
            Ok(Some(_)) => any = true,
            Ok(None) => (),
            Err(_) => return false,
        }
    }
    any
}

fn pending<'a>(rows: &'a mut [Obligation], id: &str) -> Result<&'a mut Obligation> {
    let item = rows
        .iter_mut()
        .find(|r| r.id == id)
        .ok_or_else(|| HarnessError::new(format!("unknown obligation {id}")))?;
    if !matches!(item.state, State::Open | State::Waiting { .. }) {
        bail!("{id} is already settled");
    }
    Ok(item)
}

fn change(task: &Task, rows: &mut Vec<Obligation>, op: Change) -> Result<()> {
    match op {
        Change::Add { source, goal } => {
            if source
                .strip_prefix("promise:")
                .is_none_or(|key| key.trim().is_empty())
            {
                bail!("add a promise with source promise:<unique id>; use inbox route for human requests");
            }
            append(rows, cycle::number(task), &source, &goal)?;
        }
        Change::Wait {
            id,
            condition,
            who,
            until,
            checkpoint,
        } => {
            let row = pending(rows, &id)?;
            wait_detail(&condition, who.as_deref(), until.as_deref(), &checkpoint)?;
            if let State::Waiting {
                until: previous,
                who: person,
                ..
            } = &row.state
            {
                if previous != &until || person != &who {
                    bail!("cannot replace a waiting condition without a decision");
                }
            }
            row.state = State::Waiting {
                condition,
                who,
                until,
                checkpoint,
            };
        }
        Change::Satisfy {
            id,
            conclusion,
            evidence,
        } => {
            let row = pending(rows, &id)?;
            required("conclusion", &conclusion)?;
            if let State::Waiting {
                until: Some(end), ..
            } = &row.state
            {
                if util::parse_iso(end)? > util::now() {
                    bail!("{id}: observation window has not ended ({end})");
                }
            }
            evidence.check(task, &row.created)?;
            row.state = State::Satisfied {
                conclusion,
                evidence,
            };
        }
        Change::Withdraw {
            id,
            decision,
            reason,
        } => {
            let row = pending(rows, &id)?;
            required("reason", &reason)?;
            if !inbox::taken_on(&task.id).iter().any(|m| {
                m.id == decision
                    && m.source != "manual"
                    && inbox::human_words(m).is_some()
                    && matches!(m.kind.as_str(), "decision" | "stop" | "change")
                    && m.at >= row.created
            }) {
                bail!("withdraw requires a subsequent user decision linked to this task");
            }
            row.state = State::Withdrawn { decision, reason };
        }
    }
    Ok(())
}

/// Route-created D1 duplicates the initial investigation. Reuse the same evidence through
/// the normal attestation path, never for a manually added or edited acceptance condition.
fn attest_route(task: &mut Task, row: &Obligation) -> Result<()> {
    let State::Satisfied {
        conclusion,
        evidence,
    } = &row.state
    else {
        return Ok(());
    };
    if row.cycle != 1
        || !task.id.starts_with("T-inbox-")
        || !task.origin.contains(&row.source)
        || task.goal != row.goal.trim()
        || !task.dod.iter().any(|item| {
            item.id == "D1"
                && item.status == "open"
                && item.text == util::one_line(&row.goal, 240)
                && item.rest.get("route_source").and_then(Value::as_str)
                    == Some(row.source.as_str())
                && item.check.is_empty()
                && item.signer.is_empty()
                && item.when.is_empty()
                && item.on.is_empty()
                && item.review.is_none()
                && item.signed.is_none()
        })
    {
        return Ok(());
    }
    let basis = format!(
        "{}: {}. {}. {}. {}",
        evidence.source, conclusion, evidence.scope, evidence.observation, evidence.method
    );
    tasks::attest_in_memory(task, "D1", &basis, "")?;
    Ok(())
}

fn apply(task: &mut Task, body: Value) -> Result<bool> {
    task.require_unarchived()?;
    if !tasks::OPEN_STATES.contains(&task.state.as_str()) {
        bail!("cannot change obligations on a {} task", task.state);
    }
    let hash = util::digest(&body.to_string(), 32);
    let request: Request = serde_json::from_value(body)
        .map_err(|e| HarnessError::new(format!("invalid obligation request: {e}")))?;
    required("request_id", &request.request_id)?;
    if request.cycle != cycle::number(task) {
        bail!("stale_cycle: reload {}", task.id);
    }
    let mut requests: BTreeMap<String, String> = serde_json::from_value(
        task.rest
            .get("obligation_requests")
            .cloned()
            .unwrap_or_else(|| json!({})),
    )
    .map_err(|e| HarnessError::new(format!("invalid request log: {e}")))?;
    if let Some(previous) = requests.get(&request.request_id) {
        if previous != &hash {
            bail!("request_id already used with different content");
        }
        return Ok(false);
    }
    if request.responsibility_rev != revision(task) {
        bail!("stale_revision: reload {}", task.id);
    }
    if request.changes.is_empty() {
        bail!("empty obligation change set");
    }
    let mut rows = read(task)?;
    let mut fulfilled = Vec::new();
    for op in request.changes {
        if let Change::Satisfy { id, .. } = &op {
            fulfilled.push(id.clone());
        }
        change(task, &mut rows, op)?;
    }
    for row in rows.iter().filter(|row| fulfilled.contains(&row.id)) {
        attest_route(task, row)?;
    }
    requests.insert(request.request_id, hash);
    write(task, &rows)?;
    task.rest
        .insert("obligation_requests".into(), json!(requests));
    Ok(true)
}

pub(crate) fn command(args: &Args) -> Result<i32> {
    let named = args.first(args.opt("task"));
    let mut task = tasks::resolve(&named)?;
    if let Some(path) = args.given("input").filter(|p| !p.is_empty()) {
        if !task.rest.contains_key("obligations") {
            crate::routing::require_writes(&commands::project()?)?;
        }
        crate::snapshot::accept::guard(&task, &named)?;
        if !task.owner.is_empty() && task.owner != tasks::me()? {
            bail!("task belongs to a different owner");
        }
        if !tasks::in_checkout(&task, &tasks::cwd_root()) {
            bail!("task belongs to a different checkout");
        }
        let text = if path == "-" {
            std::io::read_to_string(std::io::stdin())?
        } else {
            std::fs::read_to_string(path)?
        };
        if apply(&mut task, util::parse_json(&text, "obligations")?)? {
            tasks::save(&mut task)?;
        }
    }
    let rows = read(&task)?;
    let pending = gaps(&task);
    if args.flag("json") {
        commands::say(&json!({"task_id":task.id,"cycle":cycle::number(&task),"responsibility_rev":revision(&task),"obligations":rows,"gaps":pending,"waiting":waiting(&task)}).to_string());
    } else {
        commands::say(&format!(
            "{} cycle {} revision {}",
            task.id,
            cycle::number(&task),
            revision(&task)
        ));
        for row in rows {
            let detail = pending
                .iter()
                .find(|(id, _)| id == &row.id)
                .map(|(_, why)| why.as_str())
                .unwrap_or("settled");
            commands::say(&format!("{} {} — {}", row.id, row.goal, detail));
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn investigation() -> Task {
        let mut task = Task {
            state: "active".into(),
            ..Task::default()
        };
        add(&mut task, "M-42/p2", "Explain the gap").unwrap();
        task
    }

    fn satisfy() -> Value {
        json!({"request_id":"answer","cycle":1,"responsibility_rev":1,"changes":[
            {"op":"satisfy","id":"O-1","conclusion":"UTC cutoff accounts for every missing order",
                "evidence":{"source":"finance/totals revision 2","scope":"June 1 batch 3 UTC",
                "observation":"difference is zero at the same cutoff","method":"sum both exports grouped by UTC day"}}
        ]})
    }

    #[test]
    fn investigation_needs_a_reproducible_basis_and_replay_is_exactly_once() {
        let _home = crate::testutil::Home::new("obligation-basis-");
        let mut task = investigation();
        assert_eq!(add(&mut task, "M-42/p2", "Explain the gap").unwrap(), "O-1");
        assert_eq!(revision(&task), 1);
        assert!(!gaps(&task).is_empty());
        for field in ["source", "method", "scope", "observation"] {
            let mut missing = satisfy();
            missing["changes"][0]["evidence"][field] = json!(" ");
            assert!(apply(&mut task, missing).is_err());
        }
        assert!(apply(&mut task, satisfy()).unwrap());
        assert!(!apply(&mut task, satisfy()).unwrap());
        assert!(gaps(&task).is_empty());
        assert_eq!(revision(&task), 2);
        let mut changed = satisfy();
        changed["changes"][0]["conclusion"] = json!("changed");
        assert!(apply(&mut task, changed.clone()).is_err());
        changed["request_id"] = json!("r3");
        assert!(apply(&mut task, changed).is_err());
    }

    #[test]
    fn only_the_unchanged_generated_goal_reuses_investigation_evidence() {
        let home = crate::testutil::Home::new("obligation-dod-");
        let mut task = investigation();
        task.root = home.dir.path().to_string_lossy().into_owned();
        task.id = "T-inbox-example".into();
        task.goal = "Explain the gap".into();
        task.origin = vec!["M-42/p2".into()];
        let mut item = tasks::Item {
            id: "D1".into(),
            status: "open".into(),
            text: task.goal.clone(),
            ..tasks::Item::default()
        };
        item.rest.insert("route_source".into(), json!("M-42/p2"));
        task.dod.push(item);
        for cause in ["manual", "signed", "command", "changed"] {
            let mut other = task.clone();
            match cause {
                "manual" => other.dod[0].rest.clear(),
                "signed" => other.dod[0].signer = "finance".into(),
                "command" => other.dod[0].check = "make verify".into(),
                _ => other.dod[0].text = "resolve and refund".into(),
            }
            apply(&mut other, satisfy()).unwrap();
            assert_eq!(other.dod[0].status, "open");
        }
        apply(&mut task, satisfy()).unwrap();
        assert_eq!(task.dod[0].status, "attested");
        assert!(task.dod[0].evidence.contains("finance/totals"));
    }

    #[test]
    fn an_observation_can_end_a_turn_but_never_closes_by_timeout() {
        let _home = crate::testutil::Home::new("obligation-wait-");
        let mut task = investigation();
        let end = util::iso(util::now() + chrono::TimeDelta::hours(2));
        apply(&mut task,json!({"request_id":"r1","cycle":1,"responsibility_rev":1,
            "changes":[{"op":"wait","id":"O-1","condition":"check totals","until":end,"checkpoint":end}]})).unwrap();
        assert!(waiting(&task));
        assert_eq!(gaps(&task).len(), 1);
        let mut answer = satisfy();
        answer["responsibility_rev"] = json!(2);
        assert!(apply(&mut task, answer.clone()).is_err());
        let past = json!(util::iso(util::now() - chrono::TimeDelta::hours(1)));
        let row = &mut task.rest.get_mut("obligations").unwrap()[0];
        row["until"] = past.clone();
        row["checkpoint"] = past;
        assert!(!waiting(&task));
        assert_eq!(gaps(&task).len(), 1);
        assert!(apply(&mut task, answer).unwrap());
        assert!(gaps(&task).is_empty());
    }

    #[test]
    fn waiting_does_not_hide_a_second_promise_or_release_a_mixed_batch() {
        let _home = crate::testutil::Home::new("obligation-mixed-");
        let mut task = investigation();
        let next = util::iso(util::now() + chrono::TimeDelta::hours(2));
        let mut request = json!({"request_id":"w","cycle":1,"responsibility_rev":1,
            "changes":[{"op":"wait","id":"O-1","condition":"confirm cutoff","who":"finance","checkpoint":next},
            {"op":"add","source":"promise:1","goal":" "}]});
        assert!(apply(&mut task, request.clone()).is_err());
        assert_eq!(revision(&task), 1);
        request["changes"][1]["goal"] = json!("inspect the new dashboard");
        apply(&mut task, request).unwrap();
        assert!(!waiting(&task));
        assert!(promise_registered(&task, "Inspect the new dashboard."));
        assert!(!promise_registered(&task, "inspect the old dashboard"));
        transfer(&mut task, "promise:1", "moved to another task").unwrap();
        assert!(waiting(&task));
        assert!(!promise_registered(&task, "Inspect the new dashboard."));
        assert!(!gaps(&task).is_empty());
    }

    #[test]
    fn reopened_task_rejects_old_evidence_and_malformed_data_fails_closed() {
        let _home = crate::testutil::Home::new("obligation-reopen-");
        let mut task = investigation();
        apply(&mut task, satisfy()).unwrap();
        task.rest.insert("cycle".into(), json!(2));
        reopen(&mut task, "M-51/p1", "same batch still differs").unwrap();
        assert!(!gaps(&task).is_empty());
        assert!(apply(&mut task, satisfy()).is_err());
        task.rest.insert("obligations".into(), json!([]));
        assert!(!gaps(&task).is_empty());
        assert!(!waiting(&task));
    }
}
