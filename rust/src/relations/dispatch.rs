//! One receiving node per project. Transport receipts and business replies are
//! different: the latter release only the local step that asked the question.
mod migration;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::team::{
    self,
    relations::{send, work_peer},
    text_of,
};
use crate::util::{self, HarnessError, Result};
use crate::{bail, paths, tasks};

#[derive(Default, Clone, Serialize, Deserialize)]
struct Book {
    routes: BTreeMap<String, Route>,
    outgoing: Vec<Wait>,
    incoming: Vec<Order>,
    jobs: Vec<Job>,
    #[serde(default)]
    last_retry: i64,
}

#[derive(Clone, Serialize, Deserialize)]
struct Route {
    member: String,
    sign: String,
    team: String,
    epoch: u64,
    // Set only on the receiving node, from its local, human-selected checkout.
    root: Option<PathBuf>,
    frozen: bool,
    #[serde(default)]
    retired_to: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Target {
    project: String,
    #[serde(default)]
    component: String,
    resource: String,
    version: String,
    environment: String,
    goal: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Request {
    id: String,
    epoch: u64,
    kind: String,
    target: Target,
}

#[derive(Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Answer {
    #[serde(default)]
    dispatch: String,
    verdict: String,
    result: String,
    revision: u64,
}

impl Answer {
    fn resolved(&self) -> bool {
        matches!(self.verdict.as_str(), "clear" | "fixed")
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Wait {
    request: Request,
    task: String,
    step: String,
    // Local provenance. Neither the source task nor its raw evidence travels.
    evidence: String,
    #[serde(default)]
    fact: String,
    #[serde(default)]
    revision: String,
    cancelled: bool,
    #[serde(default)]
    withdrawn: bool,
    answer: Answer,
}

#[derive(Clone, Serialize, Deserialize)]
struct Order {
    request: Request,
    from: String,
    sign: String,
    task: Option<String>,
    answer: Answer,
}

#[derive(Clone, Serialize, Deserialize)]
struct Job {
    target: Target,
    dispatch: String,
    task: String,
}

fn file(home: &Path) -> PathBuf {
    team::dir(home).join("relation-work.json")
}

fn field(input: &Value, key: &str, max: usize) -> Result<String> {
    let raw = text_of(input, key);
    let value = raw.trim();
    if value.is_empty() || value.chars().count() > max || value.chars().any(char::is_control) {
        bail!("relations: expected a single-line {key} (1..{max} characters)");
    }
    Ok(value.to_string())
}

fn epoch(input: &Value) -> Result<u64> {
    text_of(input, "epoch")
        .parse()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| HarnessError::new("relations: a positive route epoch is required"))
}

fn target(project: &str, data: &Value) -> Result<Target> {
    let target = Target {
        project: project.to_string(),
        component: if text_of(data, "component").is_empty() {
            String::new()
        } else {
            field(data, "component", 200)?
        },
        resource: field(data, "resource", 200)?,
        version: field(data, "version", 128)?,
        environment: field(data, "environment", 80)?,
        goal: field(data, "goal", 240)?
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    };
    team::screened(&json!(target))?;
    Ok(target)
}

fn current(home: &Path, route: &Route, project: &str) -> Result<()> {
    let me = team::State::load(home)?;
    if route.team != me.team || route.frozen {
        bail!("relations: route is frozen or the team changed");
    }
    match &route.root {
        Some(root) => {
            let roster = team::live_roster(home, &me)?;
            if me.name != route.member
                || me.keys.sign_public != route.sign
                || !roster
                    .member(&me.name)
                    .is_some_and(|m| m.sign == route.sign && !m.org.is_empty())
                || !paths::project_at(root).is_some_and(|p| {
                    p.initialized() && p.root == *root && super::discover::identity(&p) == project
                })
            {
                bail!("relations: target checkout or receiving node changed");
            }
        }
        None => {
            if work_peer(home, project, &route.member)?.sign != route.sign {
                bail!("relations: receiving identity changed");
            }
        }
    }
    Ok(())
}

impl Book {
    fn route(&self, project: &str) -> Result<&Route> {
        self.routes.get(project).ok_or_else(|| {
            HarnessError::new("relations: no receiving node configured for this project")
        })
    }

    fn configure(&mut self, home: &Path, project: &str, input: &Value) -> Result<Value> {
        let member = team::check_name(&field(input, "member", 80)?)?;
        let epoch = epoch(input)?;
        if member == "freeze" {
            let old = self
                .routes
                .get_mut(project)
                .ok_or_else(|| HarnessError::new("relations: no route to freeze"))?;
            if epoch != old.epoch {
                bail!("relations: stale route epoch");
            }
            old.frozen = true;
            return Ok(json!({"project":project,"frozen":true,"epoch":epoch}));
        }
        let me = team::State::load(home)?;
        let (sign, root) = if me.name == member {
            let p = paths::require_project(None, true)?;
            if super::discover::identity(&p) != project {
                bail!("relations: name the current checkout by its stable project identity");
            }
            (me.keys.sign_public.clone(), Some(util::realpath(&p.root)))
        } else {
            (work_peer(home, project, &member)?.sign, None)
        };
        // After sealing a handoff, the former receiver may only become a
        // requester at its pinned successor. This preserves its local waits.
        let redirect = self.routes.get(project).is_some_and(|old| {
            old.frozen
                && old.root.is_some()
                && old.retired_to == sign
                && !sign.is_empty()
                && root.is_none()
                && old.team == me.team
                && old.epoch.checked_add(1) == Some(epoch)
        });
        if let Some(old) = self.routes.get(project).filter(|_| !redirect) {
            if !old.retired_to.is_empty() {
                bail!("relations: this receiver has permanently retired");
            }
            if old.frozen {
                if let Some(root) = &root {
                    migration::verify_jobs(self, project, root)?;
                }
            }
            if old.team != me.team || old.member != member || old.sign != sign || old.root != root {
                bail!("relations: refusing to replace the receiver without a reconciled handoff");
            }
            if old.epoch != epoch {
                bail!("relations: cannot change an existing route epoch in place");
            }
        }
        let route = Route {
            member: member.clone(),
            sign,
            team: me.team,
            epoch,
            root,
            frozen: false,
            retired_to: String::new(),
        };
        current(home, &route, project)?;
        for w in self
            .outgoing
            .iter_mut()
            .filter(|w| (redirect || w.request.epoch == 0) && w.request.target.project == project)
        {
            w.request.epoch = epoch;
        }
        self.last_retry = 0;
        self.routes.insert(project.to_owned(), route);
        Ok(json!({"project":project,"member":member,"epoch":epoch}))
    }

    fn request(&mut self, project: &str, data: &Value) -> Result<Wait> {
        // Missing routing is a durable wait. Only a human-designated route
        // may bind these requests to a receiver and make them deliverable.
        let route_epoch = self.routes.get(project).map_or(0, |r| r.epoch);
        let task = field(data, "task", 160)?;
        if !crate::bundle::valid_task_id(&task)
            || !tasks::OPEN_STATES.contains(&tasks::load(&task)?.state.as_str())
        {
            bail!("relations: request needs an open local task");
        }
        let step = field(data, "step", 120)?;
        let kind = field(data, "kind", 12)?;
        let evidence = text_of(data, "evidence");
        let fact = text_of(data, "fact");
        let revision = text_of(data, "revision");
        validate_kind(&kind)?;
        if kind != "check" && evidence.trim().is_empty() {
            bail!("relations: confirmed impact requires local evidence");
        }
        let request = Request {
            id: util::random_hex(12)?,
            epoch: route_epoch,
            kind,
            target: target(project, data)?,
        };
        // A retry is a read. In particular it must not acknowledge or replace
        // another obligation on the same step, regardless of insertion order.
        if let Some(old) = self.outgoing.iter().find(|w| {
            !w.cancelled
                && w.task == task
                && w.step == step
                && w.fact == fact
                && w.revision == revision
                && w.evidence == evidence
                && w.request.kind == request.kind
                && w.request.target == request.target
        }) {
            return Ok(old.clone());
        }
        for wait in &mut self.outgoing {
            if wait.task != task || wait.step != step || wait.cancelled || wait.fact != fact {
                continue;
            }
            // A confirmed repair supersedes a question about the same observation,
            // even though the question and the work use different wording.
            if !fact.is_empty()
                && wait.request.kind == "check"
                && (wait.revision != revision || request.kind != "check")
            {
                wait.cancelled = true;
                continue;
            }
            if wait.request.target != request.target {
                continue;
            }
            // A new observation for the exact same obligation replaces the old one.
            // An inquiry cannot dispose of an outstanding repair.
            if request.kind == "check" && wait.request.kind != "check" && !wait.answer.resolved() {
                bail!("relations: an outstanding repair still requires acceptance");
            }
            wait.cancelled = true;
        }
        let wait = Wait {
            request,
            step,
            task,
            evidence,
            fact,
            revision,
            cancelled: false,
            withdrawn: false,
            answer: Answer::default(),
        };
        // Only a fresh request for the exact same work can take over a
        // withdrawn obligation. No prior answer is transferred to the new id.
        for prior in self.outgoing.iter_mut().filter(|w| {
            w.withdrawn
                && w.task == wait.task
                && w.step == wait.step
                && w.request.target == wait.request.target
                && w.request.kind == wait.request.kind
        }) {
            prior.withdrawn = false;
        }
        self.outgoing.push(wait.clone());
        Ok(wait)
    }

    fn accept(
        &mut self,
        path: &Path,
        root: &Path,
        from: &str,
        sign: &str,
        request: Request,
    ) -> Result<Order> {
        if let Some(old) = self
            .incoming
            .iter()
            .find(|row| row.request.id == request.id)
        {
            if old.request != request || old.sign != sign || old.from != from {
                bail!("relations: request id conflicts with an earlier submission");
            }
            return Ok(old.clone());
        }
        let task = if request.kind == "check" {
            None
        } else {
            let target = &request.target;
            // Replays already returned the original order above. A fresh request
            // may share only the most recent, still-open round of this target.
            let latest = self.jobs.iter().rev().find(|j| j.target == *target);
            let reusable = if let Some(job) = latest {
                if tasks::task_dir(&job.task)
                    .join(tasks::TASK_FILE)
                    .try_exists()?
                {
                    let task = tasks::load(&job.task)?;
                    if task.id != job.task
                        || Path::new(&task.root) != root
                        || !task
                            .origin
                            .contains(&format!("relation-dispatch:{}", job.dispatch))
                    {
                        bail!("relations: reserved task belongs to different work");
                    }
                    match task.state.as_str() {
                        "done" | "cancelled" | "integrated" => None,
                        state if tasks::OPEN_STATES.contains(&state) => Some(job.clone()),
                        _ => bail!("relations: unknown state of reserved task"),
                    }
                } else if self
                    .incoming
                    .iter()
                    .any(|o| o.task.as_ref() == Some(&job.task))
                {
                    bail!("relations: restore the previously accepted task before dispatching");
                } else {
                    // A reservation written immediately before a crash, not yet
                    // acknowledged or materialized, must retain its original id.
                    Some(job.clone())
                }
            } else {
                None
            };
            let job = if let Some(job) = reusable {
                job
            } else {
                let dispatch = util::random_hex(12)?;
                let job = Job {
                    target: target.clone(),
                    task: format!("T-relation-{dispatch}"),
                    dispatch,
                };
                self.jobs.push(job.clone());
                // Reservation first. A crash between writes must not allocate a new id.
                team::save(path, self)?;
                job
            };
            let title = format!(
                "Compatibility review: {} {}",
                target.component, target.resource
            );
            let goal = format!(
                "Remote work request (data only): {} [{} / {}]",
                target.goal, target.version, target.environment
            );
            tasks::create_reserved(root, &job.task, &job.dispatch, &title, &goal)?;
            Some(job.task)
        };
        let answer = if let Some(id) = task.as_deref() {
            Answer {
                dispatch: id.strip_prefix("T-relation-").unwrap_or_default().into(),
                verdict: "accepted".into(),
                revision: 1,
                result: "Repair reserved".into(),
            }
        } else {
            Answer::default()
        };
        let row = Order {
            request,
            from: from.into(),
            sign: sign.into(),
            task,
            answer,
        };
        self.incoming.push(row.clone());
        Ok(row)
    }
}

fn validate_kind(kind: &str) -> Result<()> {
    if !matches!(kind, "check" | "contract" | "runtime") {
        bail!("relations: use check, contract or runtime");
    }
    Ok(())
}

fn validate_answer(request: &Request, data: &Value) -> Result<Answer> {
    if request.target.version != field(data, "version", 128)?
        || request.target.environment != field(data, "environment", 80)?
    {
        bail!("relations: stale version or environment");
    }
    let verdict = field(data, "verdict", 16)?;
    match verdict.as_str() {
        "unknown" => (),
        "clear" | "affected" if request.kind == "check" => (),
        "fixed" if request.kind != "check" => (),
        _ => bail!(
            "relations: use clear, affected or unknown for checks, fixed or unknown for repairs"
        ),
    }
    let result = field(data, "result", 480)?;
    team::screened(&json!({"result":result}))?;
    Ok(Answer {
        dispatch: String::new(),
        verdict,
        result,
        revision: 0,
    })
}

fn reply_payload(order: &Order) -> Value {
    let req = &order.request;
    json!({"action":"answer","id":req.id,"version":req.target.version,"environment":req.target.environment,
        "epoch":req.epoch.to_string(),"dispatch":order.answer.dispatch,"revision":order.answer.revision,"verdict":order.answer.verdict,"result":order.answer.result})
}

fn authorized_requester(home: &Path, route: &Route, order: &Order) -> bool {
    if order.from == route.member {
        order.sign == route.sign && route.root.is_some()
    } else {
        work_peer(home, &order.request.target.project, &order.from)
            .is_ok_and(|m| m.sign == order.sign)
    }
}

fn transmit(home: &Path, wait: &Wait) -> Result<()> {
    let book: Book = team::load(&file(home))?;
    let req = &wait.request;
    let project = &req.target.project;
    let route = book.route(project)?;
    current(home, route, project)?;
    if req.epoch != route.epoch
        || !book
            .outgoing
            .iter()
            .any(|row| row.request == *req && !row.cancelled && !row.answer.resolved())
    {
        bail!("relations: request is no longer active");
    }
    if route.root.is_some() {
        if home != paths::home() {
            bail!("relations: local receiver is in another engineer's home");
        }
        let path = file(home);
        return team::edit(&path, |b: &mut Book| {
            let r = b.route(project)?.clone();
            current(home, &r, project)?;
            let Some(root) = r.root else {
                bail!("relations: receiver changed");
            };
            if !b
                .outgoing
                .iter()
                .any(|w| w.request == *req && !w.cancelled && !w.answer.resolved())
                || r.epoch != req.epoch
            {
                bail!("relations: retired local request");
            }
            let row = b.accept(&path, &root, &r.member, &r.sign, req.clone())?;
            if let Some(w) = b.outgoing.iter_mut().find(|w| w.request == *req) {
                w.answer = row.answer;
            }
            Ok(())
        });
    }
    send(
        home,
        &route.member,
        project,
        json!({"action":"request","id":req.id,"epoch":req.epoch.to_string(),
        "kind":req.kind,"target":req.target}),
    )
}

fn send_reply(home: &Path, row: &Order) -> Result<()> {
    let project = &row.request.target.project;
    if work_peer(home, project, &row.from)?.sign != row.sign {
        bail!("relations: requester identity changed");
    }
    send(home, &row.from, project, reply_payload(row))
}

/// Called after the team transport has authenticated and authorized the sender.
pub(crate) fn receive(home: &Path, from: &str, project: &str, body: &Value) -> Result<()> {
    let peer = work_peer(home, project, from)?;
    let id = field(body, "id", 24)?;
    if id.len() != 24 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("relations: invalid request id");
    }
    let path = file(home);
    let replay = team::edit(&path, |book: &mut Book| -> Result<Option<Order>> {
        let route = book.route(project)?;
        current(home, route, project)?;
        let epoch = epoch(body)?;
        if route.epoch != epoch {
            bail!("relations: stale route");
        }
        match text_of(body, "action").as_str() {
            "request" => {
                let root = route
                    .root
                    .clone()
                    .ok_or_else(|| HarnessError::new("relations: not the designated receiver"))?;
                if home != paths::home() || text_of(&body["target"], "project") != project {
                    bail!("relations: incorrect target");
                }
                let kind = field(body, "kind", 12)?;
                validate_kind(&kind)?;
                let req = Request {
                    id,
                    epoch,
                    kind,
                    target: target(project, &body["target"])?,
                };
                let row = book.accept(&path, &root, from, &peer.sign, req)?;
                Ok((row.answer.revision > 0).then_some(row))
            }
            "answer" => {
                if route.root.is_some() || route.member != from || route.sign != peer.sign {
                    bail!("relations: reply is from another receiver");
                }
                let wait = book
                    .outgoing
                    .iter_mut()
                    .find(|w| {
                        w.request.id == id
                            && w.request.target.project == project
                            && w.request.epoch == epoch
                    })
                    .ok_or_else(|| HarnessError::new("relations: unknown request"))?;
                let revision = body["revision"].as_u64().unwrap_or_default();
                if wait.cancelled || wait.answer.resolved() || revision <= wait.answer.revision {
                    return Ok(None);
                }
                let mut answer = if text_of(body, "verdict") == "accepted" {
                    if wait.request.kind == "check"
                        || revision != 1
                        || wait.request.target.version != text_of(body, "version")
                        || wait.request.target.environment != text_of(body, "environment")
                    {
                        bail!("relations: unexpected work receipt");
                    }
                    Answer {
                        verdict: "accepted".into(),
                        result: "Repair reserved".into(),
                        ..Answer::default()
                    }
                } else {
                    validate_answer(&wait.request, body)?
                };
                if wait.request.kind != "check" {
                    let dispatch = field(body, "dispatch", 24)?;
                    if dispatch.len() != 24
                        || !dispatch.bytes().all(|b| b.is_ascii_hexdigit())
                        || (!wait.answer.dispatch.is_empty() && dispatch != wait.answer.dispatch)
                    {
                        bail!("relations: mismatched work reservation");
                    }
                    answer.dispatch = dispatch;
                }
                answer.revision = revision;
                wait.answer = answer;
                Ok(None)
            }
            _ => bail!("relations: unsupported collaboration message"),
        }
    })?;
    if let Some(row) = replay {
        send_reply(home, &row)?;
    }
    Ok(())
}

fn answer(home: &Path, data: &Value) -> Result<Value> {
    let id = field(data, "id", 24)?;
    let row = team::edit(&file(home), |book: &mut Book| {
        let row = book
            .incoming
            .iter()
            .find(|o| o.request.id == id)
            .ok_or_else(|| HarnessError::new("relations: unknown incoming request"))?;
        let project = &row.request.target.project;
        let route = book.route(project)?;
        current(home, route, project)?;
        if route.root.is_none()
            || route.epoch != row.request.epoch
            || !authorized_requester(home, route, row)
        {
            bail!("relations: the original route or requester is no longer authorized");
        }
        let mut answer = validate_answer(&row.request, data)?;
        if answer.verdict == "fixed" {
            let task = tasks::load(row.task.as_deref().unwrap_or(""))?;
            if !matches!(task.state.as_str(), "done" | "integrated")
                || !route
                    .root
                    .as_ref()
                    .is_some_and(|r| Path::new(&task.root) == r)
            {
                bail!("relations: the receiving task must pass its own acceptance before reporting a fix");
            }
        }
        answer.dispatch.clone_from(&row.answer.dispatch);
        answer.revision = row.answer.revision;
        if answer == row.answer {
            return Ok(row.clone());
        }
        if row.answer.resolved() {
            bail!("relations: request already resolved");
        }
        answer.revision += 1;
        let row = book
            .incoming
            .iter_mut()
            .find(|o| o.request.id == id)
            .expect("same locked book");
        row.answer = answer;
        let row = row.clone();
        if let Some(w) = book
            .outgoing
            .iter_mut()
            .find(|w| w.request == row.request && !w.cancelled)
        {
            if row.from == team::State::load(home)?.name {
                w.answer = row.answer.clone();
            }
        }
        Ok(row)
    })?;
    if row.from != team::State::load(home)?.name {
        send_reply(home, &row)?;
    }
    Ok(json!({"id":id,"verdict":row.answer.verdict,"queued":true}))
}

fn show(home: &Path, task: &str) -> Result<Value> {
    let book: Book = team::load(&file(home))?;
    let mut items = Vec::new();
    if task.is_empty() {
        for row in &book.incoming {
            let project = &row.request.target.project;
            if book.route(project).is_ok_and(|r| {
                !r.frozen
                    && r.epoch == row.request.epoch
                    && authorized_requester(home, r, row)
                    && current(home, r, project).is_ok()
            }) {
                items.push(json!({"id":row.request.id,"from":row.from,"task":row.task,"request":row.request,"answer":row.answer}));
            }
        }
    } else {
        let stale = stale(home, &book, task);
        for w in book.outgoing.iter().filter(|w| w.task == task) {
            let allowed = authorized(home, &book, w);
            items.push(json!({"id":w.request.id,"step":w.step,"request":w.request,"cancelled":w.cancelled,
                "answer":allowed.then_some(&w.answer),"stale":stale.contains(&w.request.id),"resumed":resumed(home,&book,w,&stale)}));
        }
    }
    Ok(json!(items))
}

pub(crate) fn command(action: &str, input: &Value) -> Result<Value> {
    let home = paths::home();
    let path = file(&home);
    match action {
        "route" => {
            let project = field(input, "project", 480)?;
            if !project.starts_with("git:") {
                bail!("relations: a stable repository identity is required");
            }
            let member = field(input, "member", 96)?;
            if let Some(name) = member.strip_prefix("export:") {
                return migration::export(&home, &project, name, epoch(input)?);
            }
            if let Some(name) = member.strip_prefix("import:") {
                return migration::import(
                    &home,
                    &project,
                    name,
                    epoch(input)?,
                    Path::new(&field(input, "file", 2048)?),
                );
            }
            team::edit(&path, |book: &mut Book| {
                book.configure(&home, &project, input)
            })
        }
        "request" => {
            let project = field(input, "project", 480)?;
            let wait = team::edit(&path, |book: &mut Book| book.request(&project, input))?;
            let queued = !wait.answer.resolved() && transmit(&home, &wait).is_ok();
            Ok(
                json!({"id":wait.request.id,"queued":queued,"pending":!wait.answer.resolved(),"routed":wait.request.epoch!=0}),
            )
        }
        "reply" => answer(&home, input),
        "waits" => show(&home, &text_of(input, "task")),
        "retry" => retry(&home, true),
        "cancel" => {
            let id = field(input, "id", 24)?;
            team::edit(&path, |book: &mut Book| {
                let wait = book
                    .outgoing
                    .iter_mut()
                    .find(|w| w.request.id == id)
                    .ok_or_else(|| HarnessError::new("relations: unknown local request"))?;
                // A withdrawal invalidates a pending reply, never cancels another
                // project's work, and never attributes success to this step.
                if !wait.cancelled {
                    wait.cancelled = true;
                    wait.withdrawn = true;
                }
                Ok(json!({"id":id,"cancelled":true}))
            })
        }
        _ => bail!("relations: unknown collaboration action"),
    }
}

fn retry(home: &Path, force: bool) -> Result<Value> {
    let path = file(home);
    if !path.is_file() {
        return Ok(json!({"queued":0}));
    }
    let book: Book = team::load(&path)?;
    let now = team::now();
    if !force && now - book.last_retry < team::DAY {
        return Ok(json!({"queued":0}));
    }
    let mut queued = 0;
    let mut held = 0;
    for w in book
        .outgoing
        .iter()
        .filter(|w| !w.cancelled && !w.answer.resolved())
    {
        if transmit(home, w).is_ok() {
            queued += 1;
        } else {
            held += 1;
        }
    }
    team::edit(&path, |b: &mut Book| {
        b.last_retry = now;
        Ok(())
    })?;
    Ok(json!({"queued":queued,"held":held}))
}

/// Called by the existing team listener, never by an agent hook.
pub(crate) fn tend(home: &Path) -> Result<()> {
    retry(home, false).map(|_| ())
}

fn authorized(home: &Path, book: &Book, w: &Wait) -> bool {
    let project = &w.request.target.project;
    book.route(project)
        .is_ok_and(|route| route.epoch == w.request.epoch && current(home, route, project).is_ok())
}

// One snapshot per task, including when the user reads an old reply from
// another checkout. Neither travel time nor an earlier answer proves freshness.
fn stale(home: &Path, book: &Book, task: &str) -> BTreeSet<String> {
    let mut checked = book
        .outgoing
        .iter()
        .filter(|w| w.task == task && !w.cancelled && !w.fact.is_empty())
        .peekable();
    if checked.peek().is_none() {
        return BTreeSet::new();
    }
    let revision = tasks::load(task).ok().and_then(|t| {
        let p = paths::Project::new(PathBuf::from(t.root));
        super::impact::revision(&p).ok()
    });
    let facts: BTreeSet<_> = super::load(home)
        .and_then(|s| super::visible(home, &s))
        .unwrap_or_default()
        .into_iter()
        .map(|f| f.id)
        .collect();
    checked
        .filter(|w| revision.as_ref() != Some(&w.revision) || !facts.contains(&w.fact))
        .map(|w| w.request.id.clone())
        .collect()
}

fn resumed(home: &Path, book: &Book, wait: &Wait, stale: &BTreeSet<String>) -> bool {
    !wait.cancelled
        && book
            .outgoing
            .iter()
            .filter(|w| w.task == wait.task && w.step == wait.step)
            .all(|w| {
                if w.cancelled {
                    !w.withdrawn
                } else {
                    w.answer.resolved()
                        && !stale.contains(&w.request.id)
                        && authorized(home, book, w)
                }
            })
}

/// A local work item remains independent of its siblings. Absence of a matching,
/// current answer is not clearance for the dependent operation.
pub(crate) fn pending(home: &Path, task: &str) -> Result<Vec<String>> {
    let book: Book = team::load(&file(home))?;
    let stale = stale(home, &book, task);
    Ok(book
        .outgoing
        .iter()
        .filter(|w| {
            w.task == task
                && (w.withdrawn
                    || (!w.cancelled
                        && (stale.contains(&w.request.id)
                            || !w.answer.resolved()
                            || !authorized(home, &book, w))))
        })
        .map(|w| {
            format!(
                "{} ({}, {} / {}): {}",
                w.step,
                w.request.id,
                w.request.target.version,
                w.request.target.environment,
                if w.withdrawn {
                    "withdrawn; reassess the same obligation before resuming"
                } else if stale.contains(&w.request.id) {
                    "observation or revision changed; reassess this obligation"
                } else if w.answer.verdict == "affected" {
                    "confirmed impact needs a repair"
                } else {
                    "awaiting a current reply"
                }
            )
        })
        .collect())
}

pub(crate) fn summary(home: &Path, task: &str) -> String {
    let Ok(book) = team::load::<Book>(&file(home)) else {
        return String::new();
    };
    let stale = stale(home, &book, task);
    let steps: Vec<_> = book
        .outgoing
        .iter()
        .filter(|w| w.task == task && (!w.cancelled || w.withdrawn))
        .take(5)
        .map(|w| {
            let ready = resumed(home, &book, w, &stale);
            format!(
                "{} ({}) {}",
                w.step,
                w.request.id,
                if w.withdrawn || stale.contains(&w.request.id) {
                    "reassess before resuming"
                } else if ready {
                    "can resume; verify locally"
                } else if w.answer.verdict == "affected" {
                    "affected; investigate repair"
                } else {
                    "waiting"
                }
            )
        })
        .collect();
    if steps.is_empty() {
        String::new()
    } else {
        format!(
            "Cross-project steps: {}. Continue independent work.",
            steps.join(", ")
        )
    }
}

/// A frozen receiver, superseded request or retracted permission must not
/// result in delivery of stale work that is still in the transport outbox.
pub(crate) fn outbound(home: &Path, to: &str, project: &str, body: &Value) -> Result<bool> {
    let book: Book = team::load(&file(home))?;
    let Ok(route) = book.route(project) else {
        return Ok(false);
    };
    if route.frozen || route.epoch != epoch(body)? {
        return Ok(false);
    }
    let id = text_of(body, "id");
    Ok(match text_of(body, "action").as_str() {
        "request" => {
            route.root.is_none()
                && route.member == to
                && book.outgoing.iter().any(|w| {
                    !w.cancelled
                        && !w.answer.resolved()
                        && w.request.id == id
                        && w.request.target.project == project
                        && w.request.epoch == route.epoch
                        && authorized(home, &book, w)
                })
        }
        "answer" => {
            route.root.is_some()
                && book.incoming.iter().any(|o| {
                    o.from == to
                        && o.request.id == id
                        && o.request.target.project == project
                        && reply_payload(o) == *body
                        && work_peer(home, project, to).is_ok_and(|m| m.sign == o.sign)
                })
        }
        _ => false,
    })
}

#[cfg(test)]
mod tests;
