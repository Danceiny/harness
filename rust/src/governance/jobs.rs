//! Durable batch transitions live in the same atomic commit as the resulting operations.
//! A single local runner holds the execution lease, never the ledger lock during inference.
use super::*;
use std::{
    process::{Command, Stdio},
    time::Duration,
};

const RESERVE: u64 = 32768;
#[derive(Default, Deserialize, Serialize)]
pub(super) struct Book {
    policies: BTreeMap<String, Value>,
    batches: Vec<Value>,
    last: BTreeMap<String, i64>,
}

impl Book {
    pub(super) fn check(&self) -> Result<()> {
        for b in &self.batches {
            let valid = b["revision"].as_u64().is_some_and(|r| r < u64::MAX)
                && b["started"].is_i64()
                && b["id"].is_string()
                && b["items"].as_array().is_some_and(|xs| {
                    xs.iter().all(|x| {
                        x["task"].as_str().is_some_and(safe_id)
                            && x["project"].is_string()
                            && x["attempts"].is_array()
                            && x["operations"].is_array()
                            && x["version"].is_string()
                    })
                });
            if !valid {
                bail!("invalid governance batch ledger")
            }
        }
        Ok(())
    }
}

fn policy<'a>(book: &'a Book, p: &str) -> Option<&'a Value> {
    let global = book.policies.get("*")?;
    if global["enabled"] != true {
        return None;
    }
    book.policies
        .get(p)
        .or(Some(global))
        .filter(|v| v["enabled"] == true && v["provider"] == global["provider"])
}

pub(super) fn overview(l: &Ledger, projects: &BTreeSet<String>) -> Result<Value> {
    let mut batches = l.jobs.batches.clone();
    batches.reverse();
    // Materialize a bounded set of version-matching originals for display only.
    if !batches.is_empty() {
        let inputs = Inputs::new()?;
        for x in batches
            .iter_mut()
            .flat_map(|b| b["items"].as_array_mut().into_iter().flatten())
            .filter(|x| x["state"] == "done")
            .take(24)
        {
            if let Ok(s) = members(&[field(x, "task")?.into()]).and_then(|ts| inputs.inspect(&ts)) {
                if s.versions
                    .get(field(x, "task")?)
                    .is_some_and(|v| x["version"] == *v)
                {
                    x["source"] = json!(s.rows[0].to_string());
                }
            }
        }
    }
    let provider = worker::provider().ok();
    Ok(
        json!({"projects":projects,"provider":provider,"policies":l.jobs.policies,"metrics":metrics::report(&l.jobs.batches)?,"batches":batches}),
    )
}
fn state(b: &Value) -> &str {
    b["state"].as_str().unwrap_or("")
}
fn bump(b: &mut Value, next: &str) {
    b["state"] = json!(next);
    b["revision"] = json!(b["revision"].as_u64().unwrap_or_default() + 1);
    b["elapsed_ms"] = json!((util::now()
        .timestamp_millis()
        .saturating_sub(b["started"].as_i64().unwrap_or_default()))
    .max(0));
}
fn terminal(b: &Value) -> bool {
    matches!(state(b), "completed" | "cancelled" | "stopped")
}
fn configure(l: &mut Ledger, r: &Value) -> Result<Value> {
    let p = field(r, "project")?;
    if p != "*"
        && !l.jobs.policies.contains_key(p)
        && !scheduler::inventory()?
            .0
            .iter()
            .any(|t| sources::project(t) == p)
    {
        bail!("unknown project")
    }
    let mut v = r
        .get("policy")
        .ok_or_else(|| HarnessError::new("policy required"))?
        .clone();
    if v.is_null() && p != "*" {
        l.jobs.policies.remove(p);
    } else {
        if !v["enabled"].is_boolean()
            || !matches!(v["mode"].as_str(), Some("idle" | "scheduled" | "manual"))
            || !matches!(v["interval_minutes"].as_u64(), Some(1..=10080))
            || !matches!(v["daily_tokens"].as_u64(), Some(0..=1_000_000_000))
            || v["validation_tokens"]
                .as_u64()
                .is_none_or(|n| n > v["daily_tokens"].as_u64().unwrap())
        {
            bail!("invalid governance policy")
        }
        if v["enabled"] == true {
            v["provider"] = json!(worker::provider()?);
        }
        l.jobs.policies.insert(p.to_string(), v);
    }
    Ok(json!({"policies":l.jobs.policies}))
}
fn item(task: &Task, version: &str) -> Value {
    json!({"task":task.id,"project":sources::project(task),"version":version,"state":"pending","attempts":[],"operations":[]})
}
fn enqueue(
    l: &mut Ledger,
    p: &str,
    key: &str,
    trigger: &str,
    op: Option<&Operation>,
) -> Result<Value> {
    if let Some(b) = l.jobs.batches.iter().find(|b| b["request_id"] == key) {
        if b["project"] != p || b["trigger"] != trigger {
            bail!("request already used")
        }
        return Ok(b.clone());
    }
    if policy(&l.jobs, p).is_none() {
        bail!("project not authorized for model use")
    }
    let (mut tasks, gaps) = scheduler::inventory()?;
    if !gaps.is_empty() {
        bail!("inventory incomplete, resolve governance gaps first")
    }
    tasks.sort_by_key(|t| t.id.clone());
    let mut items = vec![];
    let mut checked = 0;
    let inputs = Inputs::new()?;
    for task in tasks {
        let project = sources::project(&task);
        if project.is_empty() || (p != "*" && p != project) || policy(&l.jobs, &project).is_none() {
            continue;
        }
        if op.is_some_and(|o| !o.tasks.contains(&task.id)) {
            continue;
        }
        checked += 1;
        let snapshot = inputs.inspect(std::slice::from_ref(&task))?;
        let version = &snapshot.versions[&task.id];
        if op.is_none()
            && (l.reviewed.get(&task.id) == snapshot.versions.get(&task.id)
                || l.jobs.batches.iter().any(|b| {
                    (!terminal(b) || trigger != "manual")
                        && b["items"].as_array().is_some_and(|xs| {
                            xs.iter()
                                .any(|x| x["task"] == task.id && x["version"] == *version)
                        })
                }))
        {
            continue;
        }
        let mut x = item(&task, version);
        if let Some(o) = op {
            x["target"] = json!(o.id)
        }
        items.push(x);
        if items.len() == 12 {
            break;
        }
    }
    if checked == 0 && trigger == "manual" {
        bail!("no authorized tasks in selection")
    }
    if items.is_empty() && trigger != "manual" {
        return Ok(Value::Null);
    }
    let now = util::now();
    let b = json!({"id":format!("B-{}",util::random_hex(8)?),"request_id":key,"project":p,"at":util::iso(now),"started":now.timestamp_millis(),"trigger":trigger,"checked":checked,"revision":1,"elapsed_ms":0,"state":if items.is_empty(){"completed"}else{"queued"},"items":items});
    l.jobs.batches.push(b.clone());
    Ok(b)
}
fn control(l: &mut Ledger, r: &Value, cmd: &str) -> Result<Value> {
    let id = field(r, "id")?;
    let b = l
        .jobs
        .batches
        .iter_mut()
        .find(|b| b["id"] == id)
        .ok_or_else(|| HarnessError::new("unknown batch"))?;
    if b["revision"] != r["revision"] {
        bail!("stale batch revision; refresh")
    }
    let running = b["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| state(x) == "running");
    let next = match cmd {
        "pause" if !terminal(b) => {
            if running {
                "pausing"
            } else {
                "paused"
            }
        }
        "resume" if matches!(state(b), "waiting" | "paused") => "queued",
        "cancel" if !terminal(b) => {
            if running {
                "cancelling"
            } else {
                "cancelled"
            }
        }
        "stop" if !terminal(b) => "stopped",
        "retry" if terminal(b) => {
            let mut count = 0;
            for x in b["items"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .filter(|x| state(x) == "failed")
            {
                x["state"] = json!("pending");
                count += 1;
            }
            if count == 0 {
                bail!("no failed items")
            }
            "queued"
        }
        _ => bail!("invalid batch transition"),
    };
    bump(b, next);
    Ok(b.clone())
}
pub(super) fn command(r: &Value) -> Result<Value> {
    commands::human("control model-backed governance batches")?;
    let cmd = field(r, "command")?;
    let out = edit(true, |l| {
        if l.paused && !matches!(cmd, "policy" | "pause" | "cancel" | "stop") {
            bail!("governance paused")
        }
        match cmd {
            "policy" => configure(l, r),
            "start" => enqueue(
                l,
                field(r, "project")?,
                field(r, "request_id")?,
                "manual",
                None,
            ),
            "validate" => validation(l, field(r, "id")?, "validate"),
            _ => control(l, r, cmd),
        }
    })?;
    wake()?;
    Ok(out)
}
fn validation(l: &mut Ledger, id: &str, trigger: &str) -> Result<Value> {
    let op = l
        .operations
        .iter()
        .find(|o| {
            o.active
                && o.id == id
                && matches!(o.kind.as_str(), "compact" | "learn")
                && o.tasks.len() == 1
        })
        .cloned()
        .ok_or_else(|| HarnessError::new("select a live single-task artifact"))?;
    if trigger != "repair" && metrics::failed(id) {
        bail!("artifact quarantined")
    }
    if !Inputs::new()?.current(&op) {
        bail!("source changed")
    }
    enqueue(l, &op.project, &util::random_hex(12)?, trigger, Some(&op))
}

pub(super) fn restart(l: &Ledger) -> Result<()> {
    if !l.paused
        && policy(&l.jobs, "*").is_some()
        && (l
            .jobs
            .policies
            .values()
            .any(|v| v["enabled"] == true && v["mode"] != "manual")
            || l.jobs
                .batches
                .iter()
                .any(|b| !terminal(b) && state(b) != "paused"))
    {
        wake()?;
    }
    Ok(())
}
fn wake() -> Result<()> {
    if cfg!(test) {
        return Ok(());
    }
    if util::locked_within(&directory().join("batch-runner"), Duration::ZERO)?.is_none() {
        return Ok(());
    }
    let mut child = Command::new(std::env::current_exe()?)
        .env("HARNESS_ENGINEER", crate::machine::current()?)
        .args(["govern", "batch-runner", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
fn auto(l: &mut Ledger) -> Result<bool> {
    if policy(&l.jobs, "*").is_none() {
        return Ok(false);
    }
    let now = util::now().timestamp();
    let mut enabled = false;
    let projects = scheduler::inventory()?
        .0
        .iter()
        .map(sources::project)
        .collect::<BTreeSet<_>>();
    for p in projects {
        let Some(v) = policy(&l.jobs, &p) else {
            continue;
        };
        if p.is_empty() || v["mode"] == "manual" {
            continue;
        }
        enabled = true;
        let interval = if v["mode"] == "scheduled" {
            v["interval_minutes"].as_i64().unwrap_or(60) * 60
        } else {
            60
        };
        if now - l.jobs.last.get(&p).copied().unwrap_or_default() < interval {
            continue;
        }
        let mode = v["mode"].as_str().unwrap_or("idle").to_owned();
        l.jobs.last.insert(p.clone(), now);
        if l.jobs
            .batches
            .iter()
            .any(|b| !terminal(b) && (b["project"] == p || b["project"] == "*"))
        {
            continue;
        }
        enqueue(l, &p, &util::random_hex(12)?, &mode, None)?;
    }
    Ok(enabled)
}
fn recover(l: &mut Ledger) {
    for b in &mut l.jobs.batches {
        let mut changed = false;
        for x in b["items"].as_array_mut().unwrap() {
            if state(x) == "running" {
                x["state"] = json!("unknown");
                x["reason"] = json!("interrupted call; reconcile before retry");
                let unknown = json!({"at":x["dispatch_at"],"validation":x["target"].is_string(),"tokens":null});
                x["attempts"].as_array_mut().unwrap().push(unknown);
                changed = true;
            }
        }
        if changed {
            let next = match state(b) {
                "pausing" => "paused",
                "cancelling" => "cancelled",
                "stopped" => "stopped",
                _ => "queued",
            };
            bump(b, next);
        }
    }
}
fn budget(book: &Book, p: &str, validation: bool, repair: bool) -> Result<String> {
    let v = policy(book, p).ok_or_else(|| HarnessError::new("project authorization required"))?;
    let provider = field(v, "provider")?.to_owned();
    if worker::provider()? != provider {
        bail!("configured provider changed; authorize again")
    }
    check_budget(
        book,
        p,
        if validation { 2 * RESERVE } else { 0 },
        if !validation || repair { RESERVE } else { 0 },
    )?;
    Ok(provider)
}
fn check_budget(book: &Book, p: &str, needed: u64, generation: u64) -> Result<()> {
    let day = util::now().format("%Y-%m-%d").to_string();
    for scope in ["*", p] {
        let Some(limit) = book.policies.get(scope) else {
            continue;
        };
        let mut total = 0u64;
        let mut checks = 0u64;
        for x in book
            .batches
            .iter()
            .flat_map(|b| b["items"].as_array().into_iter().flatten())
        {
            if scope != "*" && x["project"] != scope {
                continue;
            }
            for a in x["attempts"].as_array().into_iter().flatten() {
                if !a["at"].as_str().unwrap_or("").starts_with(&day) {
                    continue;
                }
                let n = a["tokens"]
                    .as_u64()
                    .ok_or_else(|| HarnessError::new("unknown usage; daily budget held"))?;
                total = total.saturating_add(n);
                if a["validation"] == true {
                    checks = checks.saturating_add(n)
                }
            }
        }

        if needed > 0
            && checks.saturating_add(needed)
                > limit["validation_tokens"].as_u64().unwrap_or_default()
        {
            bail!("validation budget exhausted")
        }
        if total.saturating_add(needed + generation)
            > limit["daily_tokens"].as_u64().unwrap_or_default()
        {
            bail!("daily token budget exhausted")
        }
    }
    Ok(())
}
fn prepare(l: &mut Ledger, i: usize, j: usize) -> Result<(Task, Value, String)> {
    let x = &l.jobs.batches[i]["items"][j].clone();
    let task = members(&[field(x, "task")?.to_owned()])?.remove(0);
    let p = sources::project(&task);
    if x["project"] != p {
        bail!("project changed")
    }
    // The redactor may mask digest-shaped strings in the prompt. Only the
    // private snapshot map is an authoritative concurrency token.
    let mut snapshot = Inputs::new()?.inspect(std::slice::from_ref(&task))?;
    let version = &snapshot.versions[&task.id];
    let row = snapshot.rows.remove(0);
    let mode_ok = policy(&l.jobs, &p).is_some_and(|v| v["mode"] == l.jobs.batches[i]["trigger"]);
    let b = &mut l.jobs.batches[i];
    if *version != x["version"]
        || (x["target"].is_null() && l.reviewed.get(&task.id).is_some_and(|v| version == v))
    {
        b["items"][j]["state"] = json!("skipped");
        bail!("source changed or already processed")
    }
    let val = x["target"].is_string();
    let repair = b["trigger"] == "repair";
    if let Some(id) = x["target"].as_str() {
        if !l.operations.iter().any(|o| {
            o.id == id
                && o.active
                && o.boundaries.get(&task.id) == snapshot.boundaries.get(&task.id)
        }) {
            b["items"][j]["state"] = json!("skipped");
            bail!("artifact withdrawn or outdated")
        }
    }
    if matches!(b["trigger"].as_str(), Some("idle" | "scheduled")) && !mode_ok {
        b["items"][j]["state"] = json!("skipped");
        bail!("automatic mode changed")
    }
    let provider = budget(&l.jobs, &p, val, repair)?;
    worker::ready(&task)?;
    Ok((task, row, provider))
}
struct Job {
    i: usize,
    j: usize,
    task: Task,
    row: Value,
    version: String,
    provider: String,
    run: String,
    trigger: String,
    target: Option<Operation>,
}
fn claim(l: &mut Ledger) -> Result<Option<Job>> {
    if l.paused {
        return Ok(None);
    }
    for i in 0..l.jobs.batches.len() {
        let b = &l.jobs.batches[i];
        if !matches!(state(b), "queued" | "waiting" | "running") {
            continue;
        }
        let Some(j) = b["items"]
            .as_array()
            .unwrap()
            .iter()
            .position(|x| state(x) == "pending")
        else {
            bump(&mut l.jobs.batches[i], "completed");
            continue;
        };
        match prepare(l, i, j) {
            Err(e) => {
                let b = &mut l.jobs.batches[i];
                let x = &mut b["items"][j];
                if x["reason"] != e.message {
                    x["reason"] = json!(e.message);
                    let next = if state(x) == "skipped" {
                        "queued"
                    } else {
                        "waiting"
                    };
                    bump(b, next);
                }
            }
            Ok((task, row, provider)) => {
                let run = util::random_hex(12)?;
                let b = &mut l.jobs.batches[i];
                bump(b, "running");
                let x = &mut b["items"][j];
                x["state"] = json!("running");
                x["run"] = json!(run);
                x["dispatch_at"] = json!(util::iso(util::now()));
                x["reason"] = Value::Null;
                let target = l.operations.iter().find(|o| x["target"] == o.id).cloned();
                return Ok(Some(Job {
                    i,
                    j,
                    task,
                    row,
                    version: field(x, "version")?.into(),
                    provider,
                    run,
                    trigger: field(b, "trigger")?.into(),
                    target,
                }));
            }
        }
    }
    Ok(None)
}

impl Job {
    fn live(&self, l: &Ledger) -> bool {
        let Some(b) = l.jobs.batches.get(self.i) else {
            return false;
        };
        // A global pause drains the current item. Revocation and explicit
        // force-stop, on the other hand, invalidate the in-flight result.
        !terminal(b)
            && b["items"][self.j]["run"] == self.run
            && policy(&l.jobs, &sources::project(&self.task))
                .is_some_and(|v| v["provider"] == self.provider)
    }
    fn call(&self, source: &str, suffix: &str, validation: bool) -> Result<Value> {
        let stop = || !read().is_ok_and(|l| self.live(&l));
        if stop() {
            bail!("dispatch revoked")
        }
        if validation {
            let l = read()?;
            let p = sources::project(&self.task);
            check_budget(
                &l.jobs,
                &p,
                if suffix == "original" {
                    2 * RESERVE
                } else {
                    RESERVE
                },
                0,
            )?;
        }
        let run = format!("{}-{suffix}", self.run);
        let mut answer = if validation {
            worker::validate(&self.task, source, &run, &self.provider, stop)?
        } else {
            worker::run(&self.task, source, &run, &self.provider, stop)?
        };
        let u = &mut answer["usage"];
        u["at"] = json!(util::iso(util::now()));
        u["validation"] = json!(validation);
        edit(true, |l| {
            let x = &mut l.jobs.batches[self.i]["items"][self.j];
            x["attempts"].as_array_mut().unwrap().push(u.clone());
            x["usage"] = u.clone();
            Ok(())
        })?;
        if let Some(err) = answer["error"].as_str() {
            if !err.is_empty() {
                bail!("{err}")
            }
        }
        if answer["usage"]["tokens"].as_u64().is_none() {
            bail!("model usage unknown")
        }
        Ok(answer)
    }
    fn execute(&self) -> Result<Value> {
        let source = self.row.to_string();
        let repair = self.trigger == "repair";
        let mut result = if self.target.is_none() || repair {
            self.call(&source, "generate", false)?
        } else {
            json!({})
        };
        if let Some(op) = &self.target {
            let text = if repair {
                field(&result, &op.kind)?
            } else {
                &op.text
            };
            let a = self.call(&source, "original", true)?;
            let b = self.call(text, "artifact", true)?;
            let mut inspected = self.row.clone();
            inspected["kind"] = json!(op.kind);
            let verdict = metrics::judge(&inspected, text, &a, &b);
            result["verdict"] = verdict;
        }
        Ok(result)
    }
    fn commit(&self, l: &mut Ledger, result: &Value) -> Result<Vec<String>> {
        let current = members(std::slice::from_ref(&self.task.id))?;
        if Inputs::new()?.inspect(&current)?.versions[&self.task.id] != self.version {
            bail!("source changed during execution")
        }
        let mut ids = vec![];
        if let Some(op) = &self.target {
            if !l.operations.iter().any(|o| o.id == op.id && o.active) {
                bail!("artifact withdrawn")
            }
            if self.trigger != "repair" {
                metrics::record_result(&op.id, &result["verdict"])?;
                return Ok(ids);
            }
            if result["verdict"]["status"] != "pass" {
                bail!("revision did not pass verification")
            }
        }
        let mut next = l.operations.len();
        let versions = json!({(self.task.id.clone()):self.version});
        for kind in ["compact", "learn"] {
            if self.target.as_ref().is_some_and(|op| op.kind != kind)
                || (kind == "learn" && result[kind].is_null())
            {
                continue;
            }
            let request = json!({"tasks":[self.task.id],"kind":kind,"scope":"task","text":field(result,kind)?,"versions":versions,"reason":field(result,"reason")?});
            let op = apply_review(l, &request)?;
            let id = field(&op, "id")?;
            if !op["active"].as_bool().unwrap_or(false) || metrics::failed(id) {
                bail!("operation previously withdrawn")
            }
            if l.operations.len() > next {
                if self.target.is_none() {
                    l.operations[next].source_chars =
                        Some(clean(&self.row.to_string()).chars().count());
                }
                ids.push(id.to_owned());
                next += 1;
            }
        }
        Ok(ids)
    }
    fn finish(&self, result: Result<Value>) -> Result<()> {
        let mut published = vec![];
        edit(true, |l| {
            let reason;
            let mut status = "done";
            match &result {
                Err(e) => {
                    reason = clean(&e.message);
                    status = "failed"
                }
                Ok(v) => {
                    // Both operations must publish together or neither may be visible.
                    let mut stage = Ledger {
                        operations: l.operations.clone(),
                        reviewed: l.reviewed.clone(),
                        pending: l.pending.clone(),
                        ..Default::default()
                    };
                    let commit = if self.live(l) {
                        self.commit(&mut stage, v)
                    } else {
                        Err(HarnessError::new("stopped or authorization withdrawn"))
                    };
                    match commit {
                        Ok(ids) => {
                            published = ids;
                            l.operations = stage.operations;
                            l.reviewed = stage.reviewed;
                            l.pending = stage.pending;
                            reason = v["reason"]
                                .as_str()
                                .or(v["verdict"]["reason"].as_str())
                                .unwrap_or_default()
                                .to_owned();
                        }
                        Err(e) => {
                            status = "failed";
                            reason = e.message
                        }
                    }
                }
            }
            let b = &mut l.jobs.batches[self.i];
            let stopped = terminal(b);
            let x = &mut b["items"][self.j];
            x["at"] = json!(util::iso(util::now()));
            x["reason"] = json!(reason);
            x["state"] = json!(if stopped { "unknown" } else { status });
            x["operations"] = json!(published);
            x["before"] = json!(self.row.to_string().chars().count());
            if let Ok(v) = &result {
                x["after"] = json!(v["compact"].as_str().unwrap_or_default().chars().count());
                x["verdict"] = v["verdict"].clone();
            }
            if !stopped {
                let next = match state(b) {
                    "pausing" => "paused",
                    "cancelling" => "cancelled",
                    _ if b["items"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|x| state(x) == "pending") =>
                    {
                        "queued"
                    }
                    _ => "completed",
                };
                bump(b, next)
            }
            Ok(())
        })?;
        if let Ok(v) = result {
            if self.trigger == "repair" {
                for id in &published {
                    metrics::record_result(id, &v["verdict"])?
                }
            }
            if let Some(op) = &self.target {
                if self.trigger != "repair"
                    && matches!(v["verdict"]["status"].as_str(), Some("failed" | "suspect"))
                {
                    let repair = metrics::failed(&op.id);
                    if repair || metrics::eligible(&op.id) {
                        edit(false, |l| {
                            if state(&l.jobs.batches[self.i]["items"][self.j]) == "done" {
                                validation(l, &op.id, if repair { "repair" } else { "recheck" })?;
                            }
                            Ok(())
                        })?;
                    }
                }
            } else if !published.is_empty() {
                edit(false, |l| {
                    if policy(&l.jobs, &sources::project(&self.task))
                        .is_some_and(|v| v["validation_tokens"].as_u64().unwrap_or(0) > 0)
                    {
                        for id in &published {
                            let op = l.operations.iter().find(|o| o.id == *id).unwrap();
                            if should_sample(&l.operations, op) && metrics::eligible(id) {
                                validation(l, id, "sample")?;
                            }
                        }
                    }
                    Ok(())
                })?;
            }
        }
        Ok(())
    }
}
// Only fresh generations have a known source size. Repairs, manual reviews
// and legacy rows must not advance a generation cohort's sampling position.
fn size_band(n: usize) -> u8 {
    match n {
        0..=1023 => 0,
        1024..=4095 => 1,
        _ => 2,
    }
}

fn should_sample(operations: &[Operation], op: &Operation) -> bool {
    let Some(n) = op.source_chars else {
        return false;
    };
    operations
        .iter()
        .take_while(|o| o.id != op.id)
        .filter(|o| {
            o.project == op.project
                && o.kind == op.kind
                && o.source_chars.map(size_band) == Some(size_band(n))
        })
        .count()
        % 10
        == 0
}

pub(super) fn serve() -> Result<Value> {
    let Some(_lease) = util::locked_within(&directory().join("batch-runner"), Duration::ZERO)?
    else {
        return Ok(json!({"running":true}));
    };
    edit(true, |l| {
        recover(l);
        Ok(())
    })?;
    let mut due = 0;
    let mut background = false;
    loop {
        let now = util::now().timestamp();
        let l = read()?;
        if l.paused || policy(&l.jobs, "*").is_none() {
            break;
        }
        if now >= due {
            background = edit(false, auto)?;
            due = now + 30;
        }
        if read()?
            .jobs
            .batches
            .iter()
            .any(|b| matches!(state(b), "queued" | "waiting" | "running"))
        {
            if let Some(job) = edit(false, claim)? {
                job.finish(job.execute())?;
                continue;
            }
        }
        let pending = read()?
            .jobs
            .batches
            .iter()
            .any(|b| matches!(state(b), "queued" | "waiting"));
        if !pending && !background {
            break;
        }
        std::thread::sleep(Duration::from_secs(if pending { 5 } else { 15 }));
    }
    Ok(json!({"running":false}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    #[test]
    fn sampling_keeps_independent_length_project_and_kind_positions() {
        let mut rows = Vec::new();
        let mut add = |project: &str, kind: &str, n: Option<usize>| {
            let op: Operation = serde_json::from_value(json!({
                "id": rows.len().to_string(), "kind":kind,"project":project,
                "title":"","reason":"","at":"","revision":"","tasks":[],
                "versions":{},"boundaries":{},"text":"","scope":"",
                "active":true,"reversible":true,"depends":[],"source_chars":n
            }))
            .unwrap();
            rows.push(op);
            should_sample(&rows, rows.last().unwrap())
        };
        assert!(!add("a", "compact", None));
        assert!(add("a", "compact", Some(1023)));
        assert!(add("a", "compact", Some(1024)));
        assert!(!add("a", "compact", Some(4095)));
        assert!(add("a", "compact", Some(4096)));
        assert!(add("b", "compact", Some(500)));
        assert!(add("a", "learn", Some(500)));
        for _ in 0..9 {
            assert!(!add("a", "compact", Some(500)));
        }
        assert!(add("a", "compact", Some(500)));
    }

    #[test]
    fn recovery_distinguishes_manual_stop_from_interrupted_calls() {
        let _h = Home::new("batch-recovery-");
        for (original, expected) in [
            ("running", "queued"),
            ("pausing", "paused"),
            ("cancelling", "cancelled"),
            ("stopped", "stopped"),
        ] {
            let mut l = Ledger::default();
            l.jobs
                .batches
                .push(json!({"state":original,"revision":4,"items":[
                {"state":"done"},{"state":"running","attempts":[]},{"state":"pending"}]}));
            recover(&mut l);
            recover(&mut l);
            let b = &l.jobs.batches[0];
            assert_eq!(state(b), expected);
            assert_eq!(b["revision"], 5);
            assert_eq!(state(&b["items"][0]), "done");
            assert_eq!(state(&b["items"][1]), "unknown");
            assert_eq!(b["items"][1]["attempts"].as_array().unwrap().len(), 1);
            assert_eq!(state(&b["items"][2]), "pending");
        }
    }

    #[test]
    fn both_caps_apply_and_unknown_spend_stops_the_day() {
        let _h = Home::new("batch-cap-");
        let mut book = Book::default();
        book.policies.insert(
            "*".into(),
            json!({"daily_tokens":100000,"validation_tokens":80000}),
        );
        book.policies.insert(
            "test".into(),
            json!({"daily_tokens":90000,"validation_tokens":70000}),
        );
        book.batches.push(json!({"items":[{"project":"test","attempts":[{"tokens":5000,"validation":true,"at":util::iso(util::now())}]}]}));
        assert!(check_budget(&book, "test", 2 * RESERVE, 0).is_err());
        assert!(check_budget(&book, "other", 2 * RESERVE, 0).is_ok());
        assert!(check_budget(&book, "test", 0, RESERVE).is_ok());
        book.batches[0]["items"][0]["attempts"][0]["tokens"] = Value::Null;
        assert!(check_budget(&book, "other", 0, RESERVE).is_err());
    }
}
