//! A business choice records intent. Unlike an auth request it cannot grant a tool permission.
//! One protected ledger per engineer gives all workbenches the same selection and execution receipt.
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::cli::Args;
use crate::tasks::{self, Task};
use crate::util::{self, HarnessError, Result};
use crate::{auth, bail, config, evidence, paths};

#[derive(Serialize, Deserialize, Default)]
struct Decision {
    id: String,
    revision: String,
    task: String,
    project: String,
    owner: String,
    question: String,
    options: Vec<String>,
    due: String,
    evidence: String,
    status: String,
    choice: String,
    via: String,
    accepted_at: String,
    receipt: String,
    worker: String,
    evidence_label: String,
    reported_by: String,
    claimed_at: String,
    result: String,
    result_evidence: String,
    finished_at: String,
}

fn path() -> PathBuf {
    paths::home().join("business-decisions.json")
}

fn read() -> Result<Vec<Decision>> {
    let Some(value) = util::read_json(&path())? else {
        return Ok(Vec::new());
    };
    serde_json::from_value(value)
        .map_err(|e| HarnessError::new(format!("invalid business decisions: {e}")))
}

fn open(task: &Task, owner: &str) -> bool {
    !owner.is_empty() && task.owner == owner && tasks::OPEN_STATES.contains(&task.state.as_str())
}

pub(crate) fn board(tasks: &[Task]) -> Result<Vec<Value>> {
    let owner = tasks::me()?;
    Ok(read()?
        .iter()
        .filter(|row| {
            row.owner == owner
                && (row.status != "pending"
                    || tasks.iter().any(|t| t.id == row.task && open(t, &owner)))
        })
        .map(|row| json!(row))
        .collect())
}

// The new session must read the target again even if ownership changed
// during the same wall-clock second as the first worker's observation.
fn readback_label(row: &Decision, worker: &str) -> String {
    if row.worker == worker {
        row.evidence_label.clone()
    } else {
        format!(
            "reconcile-{}",
            util::digest(&format!("{}:{worker}", row.evidence_label), 32)
        )
    }
}

/// Never interpolate proposal text into an agent prompt or treat it as an executable command.
pub(crate) fn reminders(task: &Task) -> Vec<String> {
    read().unwrap_or_default().into_iter()
        .filter(|row| row.task == task.id && open(task, &row.owner))
        .filter_map(|row| match row.status.as_str() {
            "accepted" => Some(format!(
                "Business choice awaiting execution (no grant): inspect `harness board --json`, then \
                 `harness decision claim --id {} --receipt {}` in the owning session. \
                 Check existing authority before acting. Use the returned evidence_label for the readback.",
                row.id, row.receipt
            )),
            "claimed" => {
                let worker = util::digest(&task.session, 32);
                let reconcile = if worker == row.worker { "" } else { " --reconcile" };
                Some(format!(
                    "Business choice already claimed. Do not replay it. Inspect target state with \
                     `harness prove --label {} --task {} -- <readback>`, then \
                     `harness decision result --id {} --receipt {}{} --status <succeeded|failed> --result <observed> --evidence <E-ID>`.",
                    readback_label(&row, &worker), row.task, row.id, row.receipt, reconcile
                ))
            }
            _ => None,
        }).collect()
}

fn text(value: &str) -> Result<String> {
    if value.trim().is_empty() || value.len() > 2048 || value.contains(char::is_control) {
        bail!("business decision fields need one nonempty line of at most 2048 bytes");
    }
    Ok(value.trim().to_owned())
}

fn offer(args: &Args, task: &Task, rows: &mut Vec<Decision>) -> Result<usize> {
    let question = text(args.opt("question"))?;
    let evidence = text(args.opt("evidence"))?;
    let options = args
        .list("option")
        .iter()
        .map(|o| text(o))
        .collect::<Result<Vec<_>>>()?;
    if !(2..=12).contains(&options.len())
        || options
            .iter()
            .enumerate()
            .any(|(i, o)| options[..i].contains(o))
    {
        bail!("offer two to twelve distinct options");
    }
    let due = match args.opt("due") {
        "" => task.deadline.clone().unwrap_or_default(),
        raw => util::iso(util::parse_iso(raw)?),
    };
    let project = paths::Project::new(&task.root).id();
    let id = format!(
        "B-{}",
        util::digest(&json!([task.id, task.owner, question]).to_string(), 32)
    );
    let index = rows.iter().position(|r| r.id == id).unwrap_or(rows.len());
    let previous = if let Some(row) = rows.get(index) {
        if row.options == options
            && row.evidence == evidence
            && row.due == due
            && row.project == project
        {
            return Ok(index);
        }
        if row.status != "pending" {
            bail!("already decided; a new decision needs a new question");
        }
        &row.revision
    } else {
        ""
    };
    // Include the previous revision: reverting a proposal must not revive an old window's choice.
    let revision = util::digest(
        &json!([previous, id, project, options, due, evidence]).to_string(),
        32,
    );
    let row = Decision {
        id,
        revision,
        task: task.id.clone(),
        project,
        owner: task.owner.clone(),
        question,
        options,
        due,
        evidence,
        status: "pending".into(),
        ..Decision::default()
    };
    if index == rows.len() {
        rows.push(row);
    } else {
        rows[index] = row;
    }
    Ok(index)
}

fn choose(args: &Args, row: &mut Decision) -> Result<()> {
    let via = auth::human_channel();
    let person = auth::vouched_for(&via);
    let engineer = config::load_engineer()?.engineer;
    if via.is_empty()
        || person.is_empty()
        || person == auth::UNVERIFIED
        || (person != row.owner && person != engineer.name)
    {
        return Err(HarnessError::refused("a business choice needs the owner's terminal or a registered channel with the owner's channel_identity"));
    }
    let choice = args.opt("option");
    if args.opt("revision") != row.revision || !row.options.iter().any(|o| o == choice) {
        bail!("proposal changed or option unknown; refresh the board");
    }
    if row.status != "pending" {
        if choice == row.choice {
            return Ok(());
        }
        bail!("a different choice was already recorded");
    }
    row.receipt = util::digest(&json!([row.id, row.revision, choice]).to_string(), 32);
    row.via = via;
    row.choice = choice.into();
    row.status = "accepted".into();
    row.accepted_at = util::iso(util::now());
    Ok(())
}

fn execute(args: &Args, row: &mut Decision, task: &Task) -> Result<()> {
    let worker = tasks::task_session();
    if worker.is_empty() || task.session != worker {
        bail!("the task's own agent session must claim and report this decision");
    }
    // This value is included in board JSON. Do not expose the raw session identifier.
    let worker = util::digest(&worker, 32);
    if row.receipt.is_empty() || args.opt("receipt") != row.receipt {
        bail!("expected the receipt of an accepted decision");
    }
    if args.path == "decision claim" {
        if row.status != "accepted" {
            bail!("already claimed; inspect the board before continuing");
        }
        // Wall-clock timestamps only have whole-second precision. The selection
        // receipt is already public, so it cannot distinguish a pre-claim run.
        row.evidence_label = format!("readback-{}", util::random_hex(16)?);
        row.worker = worker;
        row.claimed_at = util::iso(util::now());
        row.status = "claimed".into();
        return Ok(());
    }
    if row.worker != worker && !args.flag("reconcile") {
        bail!("claimed in another session; read the target state without replaying and use --reconcile");
    }
    let status = args.opt("status");
    let result = text(args.opt("result"))?;
    let id = args.opt("evidence");
    if row.status != "claimed" {
        if row.status == status && row.result == result && row.result_evidence == id {
            return Ok(());
        }
        bail!("the recorded result cannot be replaced");
    }
    if !matches!(status, "succeeded" | "failed")
        || !id.starts_with("E-")
        || id.contains(['/', '\\'])
    {
        bail!("expected succeeded or failed and a readback evidence id");
    }
    let run = evidence::load_intact(&paths::Project::new(&task.root), id)?;
    if run.id != id
        || run.task != task.id
        || row.evidence_label.is_empty()
        || run.label != readback_label(row, &worker)
        || util::parse_iso(&run.started)? < util::parse_iso(&row.claimed_at)?
        || (row.worker != worker
            && util::parse_iso(&run.started)? < util::parse_iso(&task.updated)?)
        || (status == "succeeded" && (run.exit_code != 0 || run.timed_out || run.pipeline))
    {
        bail!("need this task's post-claim readback with --label set to the current task brief's readback label, passing for success");
    }
    row.reported_by = worker;
    row.status = status.into();
    row.result = result;
    row.result_evidence = id.into();
    row.finished_at = util::iso(util::now());
    Ok(())
}

pub(crate) fn apply(args: &Args) -> Result<Value> {
    let proposed = match args.path.as_str() {
        "decision propose" => crate::commands::task_arg(args)?,
        _ => String::new(),
    };
    let file = path();
    let _ledger = util::locked(&file, util::LOCK_TIMEOUT)?;
    let mut rows = read()?;
    let existing = rows.iter().position(|r| r.id == args.opt("id"));
    let task_id = match existing {
        Some(i) => rows[i].task.as_str(),
        None if args.path == "decision propose" => &proposed,
        None => bail!("unknown business decision"),
    };
    if !crate::bundle::valid_task_id(task_id) {
        bail!("expected a full task id");
    }
    let task_file = tasks::task_dir(task_id).join(tasks::TASK_FILE);
    if !task_file.is_file() {
        bail!("no such task");
    }
    let _task = util::locked(&task_file, util::LOCK_TIMEOUT)?;
    let task = tasks::load(task_id)?;
    if task.id != task_id || !open(&task, &tasks::me()?) {
        bail!("expected an open task owned by this engineer");
    }
    let index = if let Some(index) = existing {
        let row = &mut rows[index];
        if row.owner != task.owner || row.project != paths::Project::new(&task.root).id() {
            bail!("task ownership or project changed");
        }
        match args.path.as_str() {
            "decision choose" => choose(args, row)?,
            "decision claim" | "decision result" => execute(args, row, &task)?,
            _ => bail!("unknown business decision operation"),
        }
        index
    } else {
        offer(args, &task, &mut rows)?
    };
    util::write_json(&file, &json!(rows), 0o600)?;
    Ok(json!(rows[index]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};

    fn setup() -> (Home, Task) {
        let mut home = Home::new("business-");
        home.set_more("HARNESS_HUMAN_CHANNEL", "desktop");
        home.set_more("CODEX_THREAD_ID", "");
        home.set_more("HARNESS_NOW", "2026-12-18T10:00:00Z");
        std::fs::create_dir_all(home.engineer()).unwrap();
        std::fs::write(paths::engineer_config(),
            "[engineer]\nid='ada'\nname='Ada'\n[auth]\nchannels=['desktop','other','anonymous']\nchannel_identity = { desktop = 'Ada', other = 'Bob' }\n").unwrap();
        config::forget();
        let repo = home.machine().parent().unwrap().join("repo");
        testutil::repository(&repo);
        let task = tasks::create(
            &repo,
            None,
            "Schedule",
            "",
            "1d",
            None,
            true,
            &["readback"],
            &[],
            &[],
            Some(true),
        )
        .unwrap();
        (home, task)
    }

    fn proposal(task: &Task) -> Args {
        crate::cli::parse(
            &[
                "decision",
                "propose",
                "--task",
                &task.id,
                "--question",
                "Release window?",
                "--option",
                "09:00",
                "--option",
                "16:00",
                "--evidence",
                "only two slots",
            ]
            .map(String::from),
        )
        .unwrap()
    }

    fn request(action: &str, row: &Value) -> Args {
        let mut args = Args::new(action);
        for key in ["id", "revision", "receipt"] {
            args.set(key, row[key].clone());
        }
        args.set("option", json!("09:00"));
        args
    }

    #[test]
    fn identity_stale_windows_and_selection_replay() {
        let (mut home, task) = setup();
        let mut proposal = proposal(&task);
        let first = apply(&proposal).unwrap();
        assert_eq!(apply(&proposal).unwrap(), first);
        proposal.set("task", json!("schedule"));
        assert_eq!(
            apply(&proposal).unwrap(),
            first,
            "the task by a part of its id"
        );
        proposal.set("evidence", json!("new date"));
        let second = apply(&proposal).unwrap();
        assert_eq!(first["id"], second["id"]);
        assert_ne!(first["revision"], second["revision"]);
        proposal.set("evidence", json!("only two slots"));
        let current = apply(&proposal).unwrap();
        assert_ne!(first["revision"], current["revision"]);
        assert!(apply(&request("decision choose", &first)).is_err());
        let mut choice = request("decision choose", &current);
        for channel in ["other", "anonymous"] {
            home.set_more("HARNESS_HUMAN_CHANNEL", channel);
            assert!(apply(&choice).is_err());
        }
        home.set_more("HARNESS_HUMAN_CHANNEL", "desktop");
        home.set_more("HARNESS_DELEGATED", "1");
        assert!(apply(&choice).is_err());
        home.set_more("HARNESS_DELEGATED", "");
        choice.set("option", json!("invented"));
        assert!(apply(&choice).is_err());
        assert_eq!(board(std::slice::from_ref(&task)).unwrap(), vec![current]);
        choice.set("option", json!("09:00"));
        let chosen = apply(&choice).unwrap();
        assert_eq!(chosen["status"], "accepted");
        assert_eq!(chosen["via"], "channel:desktop");
        assert!(!chosen["receipt"].as_str().unwrap().is_empty());
        assert_eq!(apply(&choice).unwrap(), chosen);
        choice.set("option", json!("16:00"));
        assert!(apply(&choice).is_err());
        assert_eq!(board(&[task]).unwrap(), vec![chosen.clone()]);
        assert_eq!(
            crate::snapshot::board_view(true).unwrap()["business_decisions"],
            json!([chosen])
        );
    }

    #[test]
    fn no_selection_after_task_closes() {
        let (_home, mut task) = setup();
        let row = apply(&proposal(&task)).unwrap();
        task.state = "cancelled".into();
        tasks::save(&mut task).unwrap();
        assert!(apply(&request("decision choose", &row)).is_err());
        assert!(board(&[task]).unwrap().is_empty());
    }

    #[test]
    fn one_worker_records_one_result_from_a_fresh_task_run() {
        let (mut home, mut task) = setup();
        let offered = apply(&proposal(&task)).unwrap();
        let selected = apply(&request("decision choose", &offered)).unwrap();
        let claim = request("decision claim", &selected);
        assert_eq!(reminders(&task).len(), 1);
        assert!(apply(&claim).is_err());
        let project = paths::Project::new(&task.root);
        let label = selected["receipt"].as_str().unwrap();
        let run = |task_id: &str, code: i32, label: &str| {
            evidence::run_recorded(
                &project,
                &evidence::CommandSpec::Shell(format!("echo readback; exit {code}")),
                label,
                task_id,
                None,
                &[],
                false,
                None,
            )
            .unwrap()
            .id
        };
        // Even a same-second passing run labelled with the public receipt cannot stand
        // in for a readback produced after the claim.
        let old = run(&task.id, 0, label);
        home.set_more("HARNESS_SESSION", "worker-a");
        assert!(apply(&claim).is_err(), "an unassigned task is not a claim");
        task.session = "worker-a".into();
        tasks::save(&mut task).unwrap();
        let mut wrong = request("decision claim", &selected);
        wrong.set("receipt", json!("unrelated"));
        assert!(apply(&wrong).is_err());
        let held = apply(&claim).unwrap();
        assert_eq!(held["status"], "claimed");
        assert_ne!(held["worker"], "worker-a");
        assert!(apply(&claim).is_err());
        let label = held["evidence_label"].as_str().unwrap();
        assert!(reminders(&task)[0].contains(label));
        let mut result = request("decision result", &selected);
        result.set("result", json!("scheduled"));
        result.set("status", json!("succeeded"));
        for id in [
            old,
            run("", 0, label),
            run(&task.id, 1, label),
            run(&task.id, 0, "another decision"),
        ] {
            result.set("evidence", json!(id));
            assert!(apply(&result).is_err());
        }
        let id = run(&task.id, 0, label);
        result.set("evidence", json!(id));
        home.set_more("HARNESS_SESSION", "worker-b");
        assert!(apply(&result).is_err());
        // Keep HARNESS_NOW frozen across the handoff. Time alone cannot reject A's readback.
        task.session = "worker-b".into();
        tasks::save(&mut task).unwrap();
        assert!(apply(&claim).is_err(), "no second execution after handoff");
        assert!(reminders(&task)[0].contains("--reconcile"));
        assert!(apply(&result).is_err());
        result.set("reconcile", json!(true));
        assert!(
            apply(&result).is_err(),
            "need readback after same-second handoff"
        );
        let prompt = reminders(&task).remove(0);
        let new_label = prompt
            .split_once("--label ")
            .unwrap()
            .1
            .split_whitespace()
            .next()
            .unwrap();
        assert_ne!(new_label, label);
        let id = run(&task.id, 0, new_label);
        result.set("evidence", json!(id));
        let recorded = apply(&result).unwrap();
        assert_ne!(recorded["worker"], recorded["reported_by"]);
        assert!(reminders(&task).is_empty());
        assert_eq!(recorded["result_evidence"], id);
        assert_eq!(recorded["status"], "succeeded");
        assert_eq!(apply(&result).unwrap(), recorded);
        result.set("status", json!("failed"));
        assert!(apply(&result).is_err());
    }
}
