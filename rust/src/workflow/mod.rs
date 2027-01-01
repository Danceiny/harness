//! The host agent supplies decisions. Infrastructure supplies commands. Only sealed
//! observations can satisfy a check. There is no goal-to-workflow dispatch table.
pub mod infra;
mod plan;
pub mod playbooks;
use crate::{
    bail,
    commands::say,
    evidence,
    paths::Project,
    tasks::{self, ItemResult, Task},
    util::{self, HarnessError, Result},
};
use plan::{Call, Facts, Plan};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

const LIMIT: usize = 65536;
const GUIDE: &str = include_str!("../../data/workflow/planner.md");

pub fn hint(project: &Project, id: &str) {
    if infra::configured(&project.root) {
        say(&format!("  Agent: use `harness workflow prompt -t {id}` to compose verification from this goal and available resources. Send only the resulting JSON on stdin to `harness workflow run -t {id}`."));
    }
}

fn file(task: &Task) -> PathBuf {
    tasks::task_dir(&task.id).join("workflow.json")
}
fn state(task: &Task) -> Result<Value> {
    util::read_json_or(&file(task), json!({"status":"not_started"}))
}
fn digest(v: &Value) -> String {
    util::digest(&v.to_string(), 64)
}

fn subject(project: &Project, task: &Task) -> Result<Value> {
    let tree = util::git_content_id_unwritten(&project.root, "");
    if tree.is_empty() {
        bail!("workflow needs a readable git worktree")
    }
    let acceptance: BTreeMap<_, _> = task.dod.iter().map(|i| (&i.id, &i.text)).collect();
    Ok(
        json!({"task":task.id,"title":task.title,"goal":task.goal,"acceptance":acceptance,
         "head":util::git_head(&project.root),"tree":tree}),
    )
}

struct Context {
    subject: Value,
    books: BTreeMap<String, Value>,
    plugins: Value,
    stamp: String,
    token: String,
}
impl Context {
    fn read(p: &Project, t: &Task, previous: &Value) -> Result<Self> {
        // The command may span a planner invocation or several observations.
        // Re-read the contract and task rather than relying on the cached Project.
        let fresh = Project::named(&p.root, p.id());
        let mut subject = subject(&fresh, &tasks::load(&t.id)?)?;
        let books = playbooks::project_catalogue(&fresh, &mut subject)?;
        let plugins = infra::discover(&p.root)?;
        if plugins.as_object().is_none_or(|m| m.is_empty()) {
            bail!("no infrastructure plugins: add a trusted .harness/infra manifest")
        }
        let stamp = digest(&json!([subject, books, plugins]));
        let token = digest(&json!([stamp, previous]));
        Ok(Self {
            subject,
            books,
            plugins,
            stamp,
            token,
        })
    }
    fn prompt(&self, p: &Project, t: &Task, previous: &Value) -> Result<Value> {
        let mut public = self.plugins.clone();
        for plugin in public.as_object_mut().unwrap().values_mut() {
            for profile in plugin["profiles"].as_object_mut().unwrap().values_mut() {
                profile.as_object_mut().unwrap().remove("run");
                if profile.get("act").is_some() {
                    profile["act"] = json!("requires authorization");
                }
            }
        }
        let past = experience(p, &self.subject);
        let history = util::read_jsonl(&past);
        // Neither facts nor planner text from another membership or approval
        // version belong in the new planner's input.
        let previous = if previous["status"] != "not_started"
            && scope(&previous["subject"]) != scope(&self.subject)
        {
            json!({"status":"stale"})
        } else {
            previous.clone()
        };
        Ok(
            json!({"instructions":GUIDE,"context":self.token,"subject":self.subject,
            "changes":tasks::changed_files(&p.root,t)?,"playbooks":self.books,"infrastructure":public,
            "last_run":previous,"experience":history.iter().rev().take(8).collect::<Vec<_>>() }),
        )
    }
}

fn scope(subject: &Value) -> String {
    digest(&json!([subject["methods"], subject["packs"]]))
}

fn experience(p: &Project, subject: &Value) -> PathBuf {
    crate::paths::project_state_dir(&p.id())
        .join(format!("workflow-experience-{}.jsonl", scope(subject)))
}

fn record(p: &Project, t: &Task, run: &Value) -> Result<()> {
    let history = tasks::task_dir(&t.id).join("workflows");
    std::fs::create_dir_all(&history)?;
    util::write_json(&history.join(format!("{}.json", digest(run))), run, 0o600)?;
    // Cross-task experience carries no task inputs, results, identifiers or commands.
    let caps: Vec<_> = run["plan"]["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| &s["capability"])
        .collect();
    let path = experience(p, &run["subject"]);
    std::fs::create_dir_all(path.parent().unwrap())?;
    util::append_jsonl(
        &path,
        &json!({"playbooks":run["plan"]["playbooks"],"capabilities":caps,"status":run["status"]}),
    )
}

fn label(run: &Value, id: &str) -> String {
    format!(
        "workflow-{}-{id}",
        &digest(&json!([
            run["id"],
            run["plan"],
            run["subject"],
            run["stamp"]
        ]))[..24]
    )
}

fn output(project: &Project, t: &Task, tag: &str, eid: &str) -> Result<Facts> {
    let meta = evidence::load_intact(project, eid)?;
    if !meta.sealed
        || meta.label != tag
        || meta.task != t.id
        || meta.exit_code != 0
        || meta.timed_out
        || meta.pipeline
        || meta.unknown.is_some()
        || meta.testbed.as_ref().is_none_or(|record| {
            !record.validation.as_ref().is_some_and(|v| v.holds())
                || record.windows.iter().any(|w| !w.satisfied)
        })
    {
        bail!("evidence {eid} does not verify {tag}")
    }
    let path = evidence::locate(project, eid)
        .ok_or_else(|| HarnessError::new("missing workflow evidence"))?;
    let log = evidence::tail(&path.join("output.log"), 1);
    let data = log.trim().strip_prefix("HARNESS_RESULT=").ok_or_else(|| {
        HarnessError::new(format!(
            "{eid}: runner needs a final HARNESS_RESULT JSON line"
        ))
    })?;
    let facts: Facts = serde_json::from_str(data)
        .map_err(|e| HarnessError::new(format!("invalid observed facts: {e}")))?;
    if facts.is_empty()
        || facts
            .values()
            .any(|v| v.trim().is_empty() || v.len() > 4096)
    {
        bail!("{eid}: empty or oversized observation")
    }
    Ok(facts)
}

fn run_call(
    p: &Project,
    t: &Task,
    run: &mut Value,
    call: &Call<'_>,
    facts: &Facts,
) -> Result<Facts> {
    let mut upstream = Facts::new();
    for (k, source) in &call.upstream {
        upstream.insert(
            k.clone(),
            facts
                .get(source)
                .ok_or_else(|| HarnessError::new(format!("missing {source}")))?
                .clone(),
        );
    }
    let id = &call.step.id;
    let tag = label(run, id);
    let vars = [
        ("HARNESS_CAPABILITY".into(), call.capability.into()),
        ("HARNESS_INPUTS".into(), json!(call.step.inputs).to_string()),
        ("HARNESS_UPSTREAM".into(), json!(upstream).to_string()),
    ];
    let mut profile = call.profile.clone();
    if let Some(bindings) = profile.get_mut("act").and_then(Value::as_object_mut) {
        for value in bindings.values_mut() {
            if let Some(key) = value["from"].as_str() {
                *value = json!(upstream[key]);
            }
        }
    }
    let row = tasks::run_capability(p, t, &tag, call.provider, &profile, &vars)?;
    run["steps"][id] = json!({"evidence":row.evidence,"detail":row.detail,"status":row.status});
    if row.status != "pass" {
        let problem = evidence::locate(p, &row.evidence)
            .filter(|_| !row.evidence.is_empty())
            .map(|dir| evidence::tail(&dir.join("output.log"), 1))
            .unwrap_or_default();
        let remedy = problem
            .strip_prefix("HARNESS_BLOCKED=")
            .map(|s| util::truncate(s, 500))
            .unwrap_or_default();
        bail!("{}: {} {}", call.step.capability, row.detail, remedy)
    }
    let found = output(p, t, &tag, &row.evidence)?;
    if found.keys().ne(call.outputs.iter()) {
        bail!("{id}: observations do not match the declared outputs")
    }
    Ok(found)
}

fn decode(v: &Value) -> Result<Plan> {
    serde_json::from_value(v.clone())
        .map_err(|e| HarnessError::new(format!("invalid workflow plan: {e}")))
}

fn verify_checks(plan: &Plan, facts: &Facts, step: Option<&str>) -> Result<()> {
    for check in &plan.checks {
        if step.is_some_and(|id| !check.fact.starts_with(&format!("{id}:"))) {
            continue;
        }
        if facts.get(&check.fact) != Some(&check.equals) {
            bail!(
                "{}: {} did not equal the required value",
                check.reason,
                check.fact
            )
        }
    }
    Ok(())
}

fn drive(p: &Project, t: &Task, ctx: &Context, run: &mut Value, resume: bool) -> Result<()> {
    let plan = decode(&run["plan"])?;
    let calls = plan.compile(&ctx.books, &ctx.plugins)?;
    if !plan.explore {
        let ids = ctx.subject["acceptance"].as_object().unwrap();
        let covered: std::collections::BTreeSet<_> =
            plan.checks.iter().flat_map(|c| &c.covers).collect();
        if covered != ids.keys().collect() {
            bail!(
                "checks must cover the current acceptance IDs: {:?}",
                ids.keys().collect::<Vec<_>>()
            )
        }
    }
    for call in &calls {
        if call.profile.get("act").is_some()
            && !crate::testbed::run::find_provider(&p.root, call.provider)?.recovery
        {
            bail!(
                "{}: an action needs a recovery-enabled provider",
                call.provider
            )
        }
    }
    if resume && calls.iter().any(|c| c.profile.get("act").is_some()) {
        bail!("reconcile the action ledger before replanning; resume cannot replay a write")
    }
    let ledger = crate::testbed::stage::checked_ledger(&p.root, &t.id)?;
    if !ledger.holds_task().is_empty() {
        bail!("unresolved testbed resources: inspect the ledger before running another workflow")
    }
    let mut facts = Facts::new();
    for call in &calls {
        let id = &call.step.id;
        run["active"] = json!(id);
        util::write_json(&file(t), run, 0o600)?;
        let found = run_call(p, t, run, call, &facts)?;
        for (key, value) in found {
            facts.insert(format!("{id}:{key}"), value);
        }
        run["facts"] = json!(facts);
        verify_checks(&plan, &facts, Some(id))?;
        if Context::read(p, t, run)?.stamp != ctx.stamp {
            bail!("workflow inputs or membership changed during execution; refresh the prompt")
        }
        run["active"] = Value::Null;
        util::write_json(&file(t), run, 0o600)?;
    }
    verify_checks(&plan, &facts, None)?;
    run["status"] = json!(if plan.explore { "observed" } else { "passed" });
    Ok(())
}

// Check the original receipts again instead of trusting a stored verdict or replaying the commands.
fn verify(p: &Project, t: &Task, run: &Value) -> Result<()> {
    if run["status"] == "not_started" {
        bail!("use harness workflow prompt to plan a check for this goal")
    }
    if run["status"] != "passed" {
        bail!("workflow {}: {}", run["status"], run["reason"])
    }
    let ctx = Context::read(p, t, run)?;
    if run["stamp"] != ctx.stamp {
        bail!("catalogue, membership, goal, plugins or worktree changed; refresh the prompt")
    }
    if !crate::testbed::ledger::Ledger::load(&tasks::task_dir(&t.id))?
        .holds_task()
        .is_empty()
    {
        bail!("unresolved resources on the testbed ledger")
    }
    if run["subject"] != ctx.subject {
        bail!("goal or worktree has changed; run a fresh workflow")
    }
    let plan = decode(&run["plan"])?;
    if plan.explore || plan.checks.is_empty() || plan.steps.is_empty() {
        bail!("no workflow checks")
    }
    let mut facts = Facts::new();
    for step in &plan.steps {
        let row = &run["steps"][&step.id];
        if row["status"] != "pass" {
            bail!("{} did not pass", step.id)
        }
        for (key, value) in output(
            p,
            t,
            &label(run, &step.id),
            row["evidence"].as_str().unwrap_or(""),
        )? {
            facts.insert(format!("{}:{key}", step.id), value);
        }
    }
    if json!(facts) != run["facts"] {
        bail!("observations disagree with sealed evidence")
    }
    verify_checks(&plan, &facts, None)
}

pub fn verdict(p: &Project, t: &Task, required: bool) -> Option<ItemResult> {
    if !required && !file(t).is_file() {
        return None;
    }
    let checked = state(t).and_then(|r| verify(p, t, &r));
    Some(ItemResult {
        id: "workflow".into(),
        text: "The workflow's observed results satisfy its checks".into(),
        source: "generic".into(),
        status: if checked.is_ok() { "pass" } else { "fail" }.into(),
        detail: checked.err().map(|e| e.message).unwrap_or_default(),
        ..Default::default()
    })
}

fn decide(p: &Project, planner: &str, prompt: &Value) -> Result<Value> {
    let text = if planner.is_empty() {
        let mut buf = String::new();
        std::io::stdin()
            .take(LIMIT as u64 + 1)
            .read_to_string(&mut buf)?;
        buf
    } else {
        if !Path::new(planner).is_absolute() {
            bail!("planner must be an absolute path to a trusted executable")
        }
        let (code, out, _) = util::capture_fed(
            &[planner.into()],
            &util::json_line(prompt)?,
            &p.root,
            Duration::from_secs(120),
            &[],
            &[],
        );
        if code != 0 {
            bail!("planner exited {code}")
        }
        out
    };
    if text.len() > LIMIT {
        bail!("plan exceeds {LIMIT} bytes")
    }
    util::parse_json(&text, "workflow plan")
}

pub fn execute(p: &Project, t: &Task, action: &str, planner: &str) -> Result<(Value, bool)> {
    if !tasks::in_checkout(t, &p.root) {
        bail!("run the workflow from the task checkout")
    }
    if action == "workflow status" {
        let mut run = state(t)?;
        if run["status"] == "passed" {
            if let Err(e) = verify(p, t, &run) {
                run["status"] = json!("blocked");
                run["reason"] = json!(e.message);
            } else {
                return Ok((run, true));
            }
        }
        // A blocked or exploratory run can still contain observations and
        // planner text. Check its audience without invoking a live plugin.
        if run["status"] != "not_started" {
            let mut subject = json!({});
            if playbooks::project_catalogue(p, &mut subject).is_err()
                || scope(&run["subject"]) != scope(&subject)
            {
                run = json!({"status":"blocked","reason":"workflow scope changed or unavailable; refresh the prompt"});
            }
        }
        return Ok((run, true));
    }
    let _guard = util::locked(
        &tasks::task_dir(&t.id).join("workflow-stage"),
        Duration::ZERO,
    )?;
    let mut prior = state(t)?;
    let resume = action == "workflow resume";
    for round in 0..4 {
        let ctx = Context::read(p, t, &prior)?;
        if matches!(action, "workflow" | "workflow prompt") {
            return Ok((ctx.prompt(p, t, &prior)?, true));
        }
        let plan = if resume {
            if prior["status"] != "running"
                || prior["stamp"] != ctx.stamp
                || prior["subject"] != ctx.subject
            {
                bail!("no interrupted run for this environment; refresh the workflow prompt")
            }
            prior["plan"].clone()
        } else {
            let value = decide(p, planner, &ctx.prompt(p, t, &prior)?)?;
            let candidate = decode(&value)?;
            if candidate.context != ctx.token {
                bail!("stale workflow context: refresh the prompt")
            }
            if Context::read(p, t, &prior)?.token != ctx.token {
                bail!("workflow inputs or membership changed while planning; refresh the prompt")
            }
            value
        };
        let mut run = json!({"id":util::random_hex(12)?,"subject":ctx.subject,"stamp":ctx.stamp,"plan":plan,
            "status":"running","steps":{},"facts":{},"started":util::iso(util::now())});
        if resume {
            run["resumed_from"] = prior["id"].clone()
        }
        util::write_json(&file(t), &run, 0o600)?;
        if let Err(e) = drive(p, t, &ctx, &mut run, resume) {
            run["status"] = json!("blocked");
            run["reason"] = json!(e.message);
        }
        util::write_json(&file(t), &run, 0o600)?;
        record(p, t, &run)?;
        // A failed exploration can inform another read. Never turn a failed
        // verification into a pass by letting the planner rewrite its predicates.
        let can_replan = run["plan"]["explore"] == true && run["plan"]["blocked"].is_null();
        if planner.is_empty() || !can_replan || round == 3 {
            let passed = run["status"] == "passed";
            return Ok((run, passed));
        }
        prior = run;
    }
    unreachable!()
}
