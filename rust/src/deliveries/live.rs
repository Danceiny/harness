//! The task supplies identity and dates. The operator supplies observations.
//! Nothing in a task's state, gate or messages is a recipient decision.
use super::{instant, outcome, report, Report};
use crate::{
    cli::Args,
    commands::{self, say},
    delivery_review,
    paths::{self, Project},
    tasks::{self, Task},
    util::{self, HarnessError, Result},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

type Book = BTreeMap<String, Record>;

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Labels {
    id: String,
    link: String,
    kind: String,
    complexity: String,
    model: String,
    arm: String,
    case: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    labels: Labels,
    effort: BTreeMap<String, Value>,
    complete: bool,
    zero_effort: Option<String>,
    uses: Vec<Value>,
    no_use: Option<String>,
    events: BTreeMap<String, Value>,
}

fn field<'a>(args: &'a Args, key: &str) -> Result<&'a str> {
    let s = args.opt(key);
    super::check(s).map_err(|_| HarnessError::new(format!("expected --{key} with a value")))?;
    Ok(s)
}

fn minutes(args: &Args, key: &str) -> Result<Option<f64>> {
    if args.opt(key).is_empty() {
        return Ok(None);
    }
    let n = args
        .number(key)
        .filter(|n| n.is_finite() && *n >= 0.)
        .ok_or_else(|| HarnessError::new(format!("--{key} requires nonnegative minutes")))?;
    Ok(Some(n))
}

fn put(items: &mut BTreeMap<String, Value>, id: &str, row: Value) -> Result<bool> {
    if let Some(old) = items.get(id) {
        if old != &row {
            return Err(HarnessError::new(format!("conflicting entry {id}")));
        }
        return Ok(false);
    }
    items.insert(id.to_owned(), row);
    Ok(true)
}

impl Record {
    fn effort(&mut self, args: &Args, evidence: &str) -> Result<()> {
        if args.flag("none") {
            if ["entry", "activity", "minutes", "wait"]
                .iter()
                .any(|k| !args.opt(k).is_empty())
                || !self.effort.is_empty()
                || self.zero_effort.as_deref().is_some_and(|s| s != evidence)
            {
                return Err(HarnessError::new("--none conflicts with recorded effort"));
            }
            self.zero_effort = Some(evidence.to_owned());
            self.complete = true;
            return Ok(());
        }
        let id = field(args, "entry")?;
        let row = json!({"id":id,"activity":field(args,"activity")?,
            "human_minutes":minutes(args,"minutes")?, "wait_minutes":minutes(args,"wait")?,
            "evidence":evidence});
        if put(&mut self.effort, id, row)? {
            self.complete = false;
            self.zero_effort = None;
        }
        if args.flag("complete") {
            self.complete = true;
        }
        Ok(())
    }

    fn used(&mut self, id: &str, version: &str, evidence: &str) {
        let row = json!({"id":id,"version":version,"evidence":evidence});
        if !self.uses.contains(&row) {
            self.uses.push(row);
        }
        self.no_use = None;
    }

    fn outcome(&mut self, args: &Args, evidence: &str, now: &str) -> Result<()> {
        let id = field(args, "entry")?;
        let kind = field(args, "event")?;
        let source = field(args, "source")?;
        if kind == "accepted" {
            if let Some(reason) = outcome::acceptance_issue(Some(source), evidence) {
                return Err(HarnessError::new(format!(
                    "cannot record acceptance: {reason}"
                )));
            }
        }
        let at = if args.opt("at").is_empty() {
            self.events
                .get(id)
                .and_then(|v| v["at"].as_str())
                .unwrap_or(now)
        } else {
            args.opt("at")
        };
        if instant(at).map_err(HarnessError::new)? > util::now() {
            return Err(HarnessError::new("cannot record a future outcome"));
        }
        let row = json!({"id":id,"kind":kind,"source":source,"at":at,"evidence":evidence});
        put(&mut self.events, id, row)?;
        Ok(())
    }

    fn add(&mut self, args: &Args, now: &str) -> Result<()> {
        let evidence = field(args, "evidence")?;
        match args.path.as_str() {
            "delivery effort" => self.effort(args, evidence)?,
            "delivery outcome" => self.outcome(args, evidence, now)?,
            "delivery use" if args.flag("none") => {
                if !self.uses.is_empty()
                    || !args.opt("capability").is_empty()
                    || !args.opt("version").is_empty()
                    || self.no_use.as_deref().is_some_and(|s| s != evidence)
                {
                    return Err(HarnessError::new(
                        "--none conflicts with actual capability use",
                    ));
                }
                self.no_use = Some(evidence.to_owned());
            }
            "delivery use" => self.used(
                field(args, "capability")?,
                field(args, "version")?,
                evidence,
            ),
            _ => return Err(HarnessError::new("unknown delivery command")),
        }
        Ok(())
    }

    fn row(&self, task: &Task, project: &str) -> Result<Value> {
        let mut row =
            serde_json::to_value(&self.labels).map_err(|e| HarnessError::new(e.to_string()))?;
        let status = match (task.state.as_str(), task.closed.as_deref()) {
            ("done", Some(_)) => "closed",
            ("integrated", Some(_)) => "merged",
            ("cancelled", _) => "failed",
            _ => "running",
        };
        let ended = match status {
            "running" => None,
            _ => Some(task.closed.as_deref().unwrap_or(&task.updated)),
        };
        let mut attempt = json!({"id":task.id,"task":task.id,"project":project,
            "started_at": task.created,"ended_at": ended,"status":status,"evidence":format!("task:{}",task.id)});
        if !self.effort.is_empty() || self.zero_effort.is_some() {
            attempt["cost"] = json!({"decisions":self.effort.values().collect::<Vec<_>>(),
                "decisions_complete":self.complete,"zero_evidence":self.zero_effort});
        }
        if !self.uses.is_empty() || self.no_use.is_some() {
            attempt["capabilities"] = json!(self.uses);
            if let Some(receipt) = &self.no_use {
                attempt["no_capability_evidence"] = json!(receipt);
            }
        }
        row["attempts"] = json!([attempt]);
        row["events"] = json!(self.events.values().collect::<Vec<_>>());
        Ok(row)
    }
}

fn track(args: &Args, book: &mut Book, task: &Task) -> Result<()> {
    let labels = Labels {
        id: field(args, "id")?.to_owned(),
        link: field(args, "link")?.to_owned(),
        kind: field(args, "kind")?.to_owned(),
        complexity: field(args, "complexity")?.to_owned(),
        model: field(args, "model")?.to_owned(),
        arm: field(args, "arm")?.to_owned(),
        case: (!args.opt("case").is_empty()).then(|| args.opt("case").to_owned()),
    };
    if let Some(r) = book.get(&task.id) {
        if r.labels != labels {
            return Err(HarnessError::new(
                "task already linked with different labels",
            ));
        }
    } else {
        book.insert(
            task.id.clone(),
            Record {
                labels,
                effort: BTreeMap::new(),
                complete: false,
                zero_effort: None,
                uses: Vec::new(),
                no_use: None,
                events: BTreeMap::new(),
            },
        );
    }
    Ok(())
}

fn snapshot(book: &Book, project: &str, now: &str, days: u32) -> Result<(Value, Report)> {
    let mut rows = vec![];
    for (key, record) in book {
        if !key.starts_with("T-") || key.contains(['/', '\\']) {
            return Err(HarnessError::new("invalid delivery task key"));
        }
        let task = tasks::load(key)?;
        if task.id != *key {
            return Err(HarnessError::new("mismatched task id"));
        }
        rows.push(record.row(&task, project)?);
    }
    let input = json!({"as_of":now,"window_days":days,"deliveries":rows});
    let parsed =
        serde_json::from_value(input.clone()).map_err(|e| HarnessError::new(e.to_string()))?;
    let r = report(parsed).map_err(HarnessError::new)?;
    Ok((input, r))
}

fn show(args: &Args, book: &Book, project: &str, now: &str) -> Result<()> {
    if args.flag("export") && args.flag("json") {
        return Err(HarnessError::new("choose --json or --export"));
    }
    let days = args.number("window").unwrap_or(7.) as u32;
    let (input, r) = snapshot(book, project, now, days)?;
    if args.flag("export") {
        say(&util::json_text(&input)?);
        return Ok(());
    }
    say(&super::display(&r, args.flag("json")).map_err(HarnessError::new)?);
    if !args.flag("json") {
        for d in &r.deliveries {
            let o = &d.outcome;
            let action = match o.qualified {
                Some(false) => "review adverse feedback",
                Some(true) => "qualified",
                None if o.delivered_at.is_none() => "record delivery when observed",
                None if o.lost_followup => "follow-up lost",
                None if o.window_complete => "follow up with recipient",
                None => "observe through window end",
            };
            let missing = if d.cost.human_minutes.is_none() {
                " | incomplete human effort"
            } else {
                ""
            };
            say(&format!(
                "{} [{}] {} | window end {}{} | {}",
                d.id,
                d.attempts
                    .iter()
                    .map(|a| a.task.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                action,
                o.window_end.as_deref().unwrap_or("unknown"),
                missing,
                o.reasons.join(", ")
            ));
        }
    }
    Ok(())
}

fn print_review(v: &Value, args: &Args) -> Result<i32> {
    if args.flag("json") {
        say(&util::json_text(v)?);
    } else {
        say(&delivery_review::render(v));
    }
    Ok(0)
}

pub(crate) fn command(args: &Args) -> Result<i32> {
    let read = args.path == "delivery report";
    let task = if read {
        None
    } else {
        Some(tasks::resolve(args.opt("task"))?)
    };
    let mut packet = None;
    if let Some(t) = &task {
        if args.path == "delivery review" {
            let v = delivery_review::prepare(t)?;
            if !args.flag("record-use") {
                return print_review(&v, args);
            }
            packet = Some(v);
        }
    }
    let project = match &task {
        Some(t) => Project::new(tasks::task_root(t)).id(),
        None => commands::project()?.id(),
    };
    if matches!(project.as_str(), "" | "." | "..") || project.contains(['/', '\\']) {
        return Err(HarnessError::new("delivery tracking requires a project id"));
    }
    let path = paths::project_state_dir(&project).join("delivery-observations-v1.json");
    let _guard = if read {
        None
    } else {
        Some(util::locked(&path, util::LOCK_TIMEOUT)?)
    };
    let mut book: Book = serde_json::from_value(util::read_json_or(&path, json!({}))?)
        .map_err(|e| HarnessError::new(format!("invalid delivery records: {e}")))?;
    let now = util::iso(util::now());
    let Some(task) = task else {
        show(args, &book, &project, &now)?;
        return Ok(0);
    };
    if args.path == "delivery track" {
        track(args, &mut book, &task)?;
    } else {
        let entry = book
            .get_mut(&task.id)
            .ok_or_else(|| HarnessError::new("link this task first with delivery track"))?;
        if let Some(v) = &mut packet {
            let reference = format!("review:{}:{}", task.id, util::digest(&v.to_string(), 32));
            let version = util::digest(include_str!("../delivery_review.rs"), 16);
            entry.used("harness.delivery.review", &version, &reference);
            v["receipt"] =
                json!({"id":"harness.delivery.review","version":version,"evidence":reference});
        } else {
            entry.add(args, &now)?;
        }
    }
    // Validate the whole cohort before replacing any data. A receipt may be
    // shared within one delivery but cannot pay for two unrelated deliveries.
    snapshot(&book, &project, &now, 7)?;
    let value = serde_json::to_value(&book).map_err(|e| HarnessError::new(e.to_string()))?;
    util::write_json(&path, &value, 0o600)?;
    if let Some(packet) = packet {
        return print_review(&packet, args);
    }
    say(&format!(
        "{} linked to {} locally",
        task.id, book[&task.id].labels.id
    ));
    Ok(0)
}
