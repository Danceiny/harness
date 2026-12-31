//! A signed answer to a local blocked task can schedule one bounded Desktop recheck.
//! Receipt handling never runs an agent. Only the listener drains this private queue.
#[path = "update.rs"]
mod update;
use super::*;
use crate::{paths, snapshot};
use std::collections::BTreeSet;
use std::time::Duration;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Queue {
    enabled: bool,
    daily_limit: u32,
    day: i64,
    used: u32,
    paused: BTreeSet<String>,
    events: Vec<Event>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Event {
    task: String,
    ask: String,
    from: String,
    sign: String,
    revision: String,
    #[serde(default)]
    project: String,
    #[serde(default)]
    commit: String,
    #[serde(default)]
    verification: String,
    reply: String,
    at: i64,
    status: String,
    detail: String,
    evidence: String,
}

impl Event {
    fn update(&mut self, status: &str, detail: &str) {
        self.status = status.into();
        self.detail = line(detail, 360);
        if !self.pending() {
            // Keep the receipt. The peer mailbox already owns the original answer.
            self.reply.clear();
        }
    }
    fn pending(&self) -> bool {
        matches!(self.status.as_str(), "queued" | "held")
    }
    // A verified answer can arrive after the request was sent but before
    // task block --ask. Pin the revision only once the exact local block exists.
    fn ready(&mut self) -> bool {
        let Ok(task) = tasks::load(&self.task) else {
            self.update("skipped", "Original task unavailable");
            return false;
        };
        if self.revision.is_empty() {
            if task.state == "blocked" && task.blocked.as_ref().is_some_and(|b| b.ask == self.ask) {
                self.revision = revision(&task);
            } else if matches!(task.state.as_str(), "done" | "integrated" | "cancelled") {
                self.update("skipped", "Original task closed");
                return false;
            } else {
                self.update("held", "Waiting for the original question to be bound");
                return false;
            }
        }
        if self.revision != revision(&task) {
            self.update("skipped", "Original task changed");
            return false;
        }
        if !self.project.is_empty() {
            let project = paths::Project::new(Path::new(&task.root));
            if crate::governance::scheduler_paused().unwrap_or(true)
                || crate::governance::admit(&task.id).is_err()
                || task.hold.is_some()
                || asks::open(&task.id).map_or(true, |open| open.iter().any(|a| a.id != self.ask))
                || tasks::all_tasks()
                    .map_or(true, |all| !tasks::waiting_for(&task, &all).is_empty())
                || crate::auth::unanswered(Some(&project))
                    .map_or(true, |pending| pending.iter().any(|r| r["task"] == task.id))
            {
                self.update(
                    "held",
                    "Waiting for another dependency, approval or scheduler",
                );
                return false;
            }
            if !crate::route::resolve("coder")
                .is_ok_and(|t| crate::route::runner_available(&t.agent))
            {
                self.update("held", "Waiting for the configured coder");
                return false;
            }
            if assist::local_check(&paths::home(), &project).is_err() {
                self.update(
                    "held",
                    "Configure the original checkout's local verification command",
                );
                return false;
            }
        }
        true
    }

    fn waiting_on(&self, ask: &Ask) -> bool {
        ask.id == self.ask
            && ask.status == asks::ASKED
            && ask.sent.as_ref().is_some_and(|sent| {
                sent.channel == "engineer" && sent.reference == format!("@{}", self.from)
            })
    }

    fn busy(&self) -> bool {
        tasks::load(&self.task).is_ok_and(|task| {
            task.state == "blocked"
                && revision(&task) == self.revision
                && tasks::focused_in(Path::new(&task.root))
                    .is_some_and(|other| other.id != task.id && other.state == "active")
        })
    }
}

impl Queue {
    fn today(&mut self) {
        let day = now().div_euclid(DAY);
        if day > self.day {
            self.day = day;
            self.used = 0;
        }
        if self.daily_limit == 0 {
            self.daily_limit = 5;
        }
    }

    fn refresh(&mut self) {
        self.today();
        for e in self.events.iter_mut().filter(|e| e.pending()) {
            if !self.enabled || now() - e.at > DAY * WAIT_DAYS {
                e.update("skipped", "Automatic checks disabled or reply expired");
            } else if self.paused.contains(&e.task) {
                e.update("held", "Paused by user");
            } else if self.used >= self.daily_limit {
                e.update("held", "Daily run budget reached");
            } else if !e.ready() {
                continue;
            } else if e.busy() {
                e.update("held", "Another task is active in this checkout");
            } else {
                e.update("queued", "Reply received; waiting to verify");
            }
        }
    }

    fn view(&mut self) -> Value {
        self.refresh();
        let events: Vec<Value> = self
            .events
            .iter()
            .rev()
            .take(50)
            .map(|e| {
                json!({"task":e.task,"ask":e.ask,"from":e.from,"at":e.at,
                "status":e.status,"detail":e.detail,"evidence":e.evidence,
                "project":e.project,"commit":e.commit,"verification":e.verification})
            })
            .collect();
        json!({"enabled":self.enabled,"daily_limit":self.daily_limit,"used":self.used,
            "paused":self.paused,"events":events})
    }
}

fn path(home: &Path) -> PathBuf {
    file(home, "wake.json")
}

/// The desktop bridge checks the person before allowing either edit.
pub fn desktop(home: &Path, action: &str, input: &Value) -> Result<Value> {
    if action == "wake_status" {
        return Ok(load::<Queue>(&path(home))?.view());
    }
    State::load(home)?;
    edit(&path(home), |q: &mut Queue| {
        match action {
            "enable_wake" => {
                q.enabled = input["enabled"]
                    .as_bool()
                    .ok_or_else(|| failed("expected enabled"))?;
                if let Some(v) = input.get("daily_limit") {
                    q.daily_limit = v
                        .as_u64()
                        .filter(|n| (1..=50).contains(n))
                        .ok_or_else(|| failed("daily_limit must be 1 to 50"))?
                        as u32;
                }
            }
            "pause_wake" => {
                let id = id_of(input, "task")?;
                if !id.starts_with("T-") || home != paths::home() || tasks::load(&id)?.id != id {
                    bail!("team: invalid local task");
                }
                if input["paused"]
                    .as_bool()
                    .ok_or_else(|| failed("expected paused"))?
                {
                    q.paused.insert(id);
                } else {
                    q.paused.remove(&id);
                }
            }
            _ => bail!("team: unknown wake action"),
        }
        Ok(q.view())
    })
}

fn revision(task: &Task) -> String {
    util::digest(&json!(task).to_string(), 32)
}

/// Invalidate a waiting check even when paused or over budget. The worker also
/// verifies the question itself, so a failed notification cannot start a run.
pub(super) fn withdrawn(home: &Path, task: &str, ask: &str) -> Result<()> {
    if !path(home).is_file() {
        return Ok(());
    }
    edit(&path(home), |q: &mut Queue| {
        for e in q
            .events
            .iter_mut()
            .filter(|e| e.task == task && e.ask == ask && e.pending())
        {
            e.update("skipped", "Question withdrawn");
        }
        Ok(())
    })
}

/// Called only after envelope, identity and outgoing request checks. Never run a task
/// supplied by another member; the local task must already wait on this exact question.
pub(super) fn received(
    home: &Path,
    id: &str,
    ask: &str,
    from: &Member,
    reply: &str,
    envelope: &Envelope,
    project: &str,
) -> Result<()> {
    if home != paths::home() || !id.starts_with("T-") || reply.trim().is_empty() {
        return Ok(());
    }
    let Ok(task) = tasks::load(id) else {
        return Ok(());
    };
    let linked = task.state == "blocked" && task.blocked.as_ref().is_some_and(|b| b.ask == ask);
    if task.id != id || (!linked && project.is_empty()) {
        return Ok(());
    }
    edit(&path(home), |q: &mut Queue| {
        q.events
            .retain(|e| now() - e.at <= KEEP_DAYS * DAY || e.status == "running");
        if q.events.iter().any(|e| e.task == id && e.ask == ask) {
            return Ok(());
        }
        q.events.push(Event {
            task: id.into(),
            ask: ask.into(),
            from: from.name.clone(),
            sign: from.sign.clone(),
            revision: if linked {
                revision(&task)
            } else {
                String::new()
            },
            project: project.into(),
            commit: text_of(&envelope.body, "commit"),
            verification: String::new(),
            reply: reply.into(),
            at: envelope.at,
            status: "queued".into(),
            detail: String::new(),
            evidence: String::new(),
        });
        q.refresh();
        Ok(())
    })
}

/// The listener can continue accepting and delivering requests during a slow runner.
/// A process-scoped file lock serializes workers, including across listener restarts.
pub(crate) fn tick(home: &Path) {
    let Ok(mut queue) = load::<Queue>(&path(home)) else {
        return;
    };
    queue.refresh();
    if !queue
        .events
        .iter()
        .any(|e| matches!(e.status.as_str(), "queued" | "running"))
    {
        return;
    }
    let Ok(Some(lock)) = util::locked_within(&file(home, "wake-worker"), Duration::ZERO) else {
        return;
    };
    let home = home.to_owned();
    let _ = std::thread::Builder::new()
        .name("team-wake".into())
        .spawn(move || {
            let _guard = lock;
            let _ = process(&home);
        });
}

fn process(home: &Path) -> Result<()> {
    if home != paths::home() {
        bail!("team: another engineer's task");
    }
    let next = edit(&path(home), |q: &mut Queue| {
        q.refresh();
        for e in q.events.iter_mut().filter(|e| e.status == "running") {
            // The previous listener exited before recording a result. A retry could
            // repeat work, so require a person to inspect the original evidence.
            e.update(
                "failed",
                "Check interrupted; inspect the original task before retrying",
            );
        }
        if live_roster(home, &State::load(home)?).is_err() {
            return Ok(None);
        }
        for event in q.events.iter_mut().filter(|e| e.status == "queued") {
            let task = tasks::load(&event.task)?;
            let key = paths::checkout(Path::new(&task.root));
            let slot = paths::tasks_dir().join(format!("desktop-{key}"));
            if let Some(guard) = util::locked_within(&slot, Duration::ZERO)? {
                return Ok(Some((event.clone(), guard)));
            }
            event.update("held", "Checkout busy");
        }
        Ok(None)
    })?;
    let Some((mut event, guard)) = next else {
        return Ok(());
    };
    if let Err(error) = recheck(home, &mut event, guard) {
        event.update("failed", &error.message);
    }
    edit(&path(home), |q: &mut Queue| {
        if let Some(record) = q
            .events
            .iter_mut()
            .find(|e| e.ask == event.ask && e.task == event.task)
        {
            if record.status == "running" || record.pending() {
                *record = event;
            }
        }
        Ok(())
    })
}

fn reserve(home: &Path, e: &Event) -> Result<bool> {
    edit(&path(home), |q: &mut Queue| {
        q.refresh();
        let Some(record) = q
            .events
            .iter_mut()
            .find(|r| r.ask == e.ask && r.task == e.task && r.status == "queued")
        else {
            return Ok(false);
        };
        q.used += 1;
        record.update("running", "Rechecking the original task");
        Ok(true)
    })
}

fn recheck(home: &Path, e: &mut Event, guard: util::LockGuard) -> Result<()> {
    let task = tasks::load(&e.task)?;
    if revision(&task) != e.revision || member(home, &e.from)?.sign != e.sign {
        e.update("skipped", "Task or member changed");
        return Ok(());
    }
    let Some(ask) = asks::load(&e.task)?.into_iter().find(|a| a.id == e.ask) else {
        e.update("skipped", "Question no longer exists");
        return Ok(());
    };
    let who = format!("@{}", e.from);
    if !e.waiting_on(&ask) {
        e.update(
            "skipped",
            "Question withdrawn, answered or no longer addressed to this member",
        );
        return Ok(());
    }
    if !e.project.is_empty() {
        if !reserve(home, e)? {
            e.update("held", "Waiting for a run slot");
            return Ok(());
        }
        let root = Path::new(&task.root);
        let project = paths::require_project(Some(root), true)?;
        if project.root != root || assist::identity(&project) != e.project {
            bail!("team: local project no longer matches the requested repair");
        }
        let check = assist::local_check(home, &project)?;
        let current = || {
            now() - e.at <= DAY * WAIT_DAYS
                && !crate::governance::scheduler_paused().unwrap_or(true)
                && crate::governance::admit(&task.id).is_ok()
                && load::<Queue>(&path(home)).is_ok_and(|q| {
                    q.enabled
                        && !q.paused.contains(&task.id)
                        && q.events.iter().any(|event| {
                            event.task == task.id && event.ask == e.ask && event.status == "running"
                        })
                })
                && member(home, &e.from).is_ok_and(|m| m.sign == e.sign)
                && assist::local_check(home, &project).is_ok_and(|c| c == check)
                && asks::open(&task.id)
                    .is_ok_and(|open| matches!(open.as_slice(), [one] if e.waiting_on(one)))
                && crate::auth::unanswered(Some(&project))
                    .is_ok_and(|items| !items.iter().any(|r| r["task"] == task.id))
                && tasks::all_tasks().is_ok_and(|all| tasks::waiting_for(&task, &all).is_empty())
        };
        let verified = update::apply(&task, &e.commit, &check, current)?;
        if !current() {
            bail!("team: original task paused or changed after verification");
        }
        e.verification = verified;
        edit(&path(home), |q: &mut Queue| {
            if let Some(r) = q
                .events
                .iter_mut()
                .find(|r| r.task == e.task && r.ask == e.ask)
            {
                r.verification.clone_from(&e.verification);
            }
            Ok(())
        })?;
    }
    // Record an assisted answer only after local verification. A failed check
    // must leave the question open and the original task blocked.
    // A peer reply is a fact, never an approval. Use the same human gates, compact
    // work order, checkout lock and evidence receipt as Desktop's manual recheck.
    asks::answer_from(&e.task, &e.ask, &e.reply, &who)?;
    let board = snapshot::board_view(true)?;
    let row = board["open"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["id"] == e.task));
    let Some(row) = row.filter(|r| r["next_action"] == "check" && r["blocked"]["ask"] == e.ask)
    else {
        e.update(
            "skipped",
            "A decision or another dependency is still outstanding",
        );
        return Ok(());
    };
    let shown = text_of(row, "block_revision");
    if revision(&tasks::load(&e.task)?) != e.revision {
        e.update("skipped", "Task changed");
        return Ok(());
    }
    if e.project.is_empty() && !reserve(home, e)? {
        e.update("skipped", "Check no longer permitted");
        return Ok(());
    }
    let receipt = snapshot::resume::run_with_lock(&e.task, &shown, Some(guard))?;
    e.evidence = text_of(&receipt, "evidence");
    let state = text_of(&receipt, "status");
    let detail = ["open", "proof", "changed"]
        .iter()
        .map(|key| text_of(&receipt, key))
        .find(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
        .unwrap_or_else(|| state.clone());
    e.update(
        match state.as_str() {
            "progress" => "checked",
            "changed" | "review" if e.project.is_empty() => "checked",
            "changed" | "review" => "review",
            _ => "failed",
        },
        &detail,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team::seal::Keys;
    use crate::testutil;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    struct Case {
        _scratch: testutil::Home,
        home: PathBuf,
        from: Member,
        task: Task,
        ask: Ask,
        reply: Envelope,
        calls: PathBuf,
    }

    impl Case {
        fn new() -> Self {
            let mut scratch = testutil::Home::new("wake-");
            scratch.set_more("HARNESS_PROJECT", "");
            scratch.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
            scratch.set_more("GIT_CONFIG_NOSYSTEM", "1");
            let home = scratch.engineer();
            let repo = scratch.dir.path().join("repo");
            testutil::repository(&repo);
            fs::create_dir_all(repo.join(".harness")).unwrap();
            fs::write(
                repo.join(".harness/project.toml"),
                "[project]\nid = \"demo\"\n[gates]\nverify = \"true\"\n",
            )
            .unwrap();
            fs::create_dir_all(&home).unwrap();
            let runner = scratch.dir.path().join("runner");
            let calls = scratch.dir.path().join("calls");
            let script = format!(
                r#"#!/bin/sh
printf '%s\n' "$1" >> '{}'
echo 'RESULT: done'
echo 'CHANGED: verified preview'
echo 'EVIDENCE: preview passed'
echo 'OPEN: none'
"#,
                calls.display()
            );
            fs::write(&runner, script).unwrap();
            fs::set_permissions(&runner, fs::Permissions::from_mode(0o755)).unwrap();
            let config = format!(
                r#"[tiers.flash]
agent = "fake"
model = "local"
[runners.fake]
command = ["{}", "{{prompt}}"]
"#,
                runner.display()
            );
            fs::write(paths::engineer_config(), config).unwrap();
            crate::config::forget();
            assert_eq!(crate::route::resolve("coder").unwrap().agent, "fake");
            let keys = Keys::new().unwrap();
            let peer = Keys::new().unwrap();
            let state = State {
                team: "demo".into(),
                name: "ada".into(),
                owner: keys.sign_public.clone(),
                keys,
                addr: "127.0.0.1:1".into(),
                ..Default::default()
            };
            save(&State::path(&home), &state).unwrap();
            let from = Member {
                name: "bob".into(),
                link: peer.link_public.clone(),
                sign: peer.sign_public.clone(),
                org: String::new(),
                addr: "127.0.0.1:2".into(),
            };
            let roster = Roster {
                team: state.team.clone(),
                version: 1,
                owner: state.name.clone(),
                members: vec![state.me(), from.clone()],
                expires: now() + DAY,
                exchange: String::new(),
            };
            take_roster(&home, &state, &roster.signed(&state.keys).unwrap()).unwrap();
            let mut task = tasks::create(
                &repo,
                None,
                "Trial delivery",
                "test preview",
                "3h",
                None,
                true,
                &["preview works"],
                &[],
                &[],
                Some(true),
            )
            .unwrap();
            let ask =
                asks::add(&task.id, "Check configuration", "bob", "preview", "", None).unwrap();
            asks::send(&task.id, &ask.id, "engineer", "@bob", "").unwrap();
            tasks::block_with_ask(
                &mut task,
                "waiting for a test environment",
                "config activation",
                "check the preview",
                &["looked up the deploy log".into()],
                "the other team controls the environment",
                &ask.id,
            )
            .unwrap();
            let envelope = Envelope::new(
                "demo",
                "bob",
                "ada",
                "reply",
                json!({"task":task.id,"id":ask.id,"what":"Configuration live"}),
            )
            .unwrap();
            let reply = Envelope::open(&envelope.signed(&peer).unwrap(), &roster, "ada").unwrap();
            Case {
                _scratch: scratch,
                home,
                from,
                task,
                ask,
                reply,
                calls,
            }
        }

        fn status(&self) -> Value {
            desktop(&self.home, "wake_status", &Value::Null).unwrap()
        }

        fn enable(&self) {
            desktop(
                &self.home,
                "enable_wake",
                &json!({"enabled":true,"daily_limit":1}),
            )
            .unwrap();
        }

        fn reply(&self) {
            take_reply(&self.home, &self.from, &self.reply).unwrap();
        }
    }

    #[test]
    fn a_valid_answer_runs_the_original_compact_order_only_once_and_records_evidence() {
        let case = Case::new();
        case.enable();
        let pause = |on: bool| {
            desktop(
                &case.home,
                "pause_wake",
                &json!({"task":case.task.id,"paused":on}),
            )
            .unwrap()
        };
        pause(true);
        case.reply();
        process(&case.home).unwrap();
        assert_eq!(case.status()["events"][0]["status"], "held");
        assert!(!case.calls.exists());
        pause(false);
        case.reply();
        tick(&case.home);
        tick(&case.home);
        // The worker takes this lock synchronously before spawning its thread.
        drop(util::locked(&file(&case.home, "wake-worker"), Duration::from_secs(30)).unwrap());
        let out = case.status();
        assert_eq!(out["events"][0]["status"], "checked", "{out}");
        assert!(!text_of(&out["events"][0], "evidence").is_empty());
        assert_eq!(out["events"][0]["detail"], "preview passed");
        case.reply();
        process(&case.home).unwrap();
        let prompt = fs::read_to_string(&case.calls).unwrap();
        assert_eq!(prompt.matches("Configuration live").count(), 1, "{prompt}");
        for item in [
            &case.task.id,
            "HANDOFF.md",
            "preview works",
            "waiting for a test environment",
        ] {
            assert!(prompt.contains(item), "{prompt}");
        }
        assert_eq!(case.status()["used"], 1);
        assert_eq!(tasks::load(&case.task.id).unwrap().state, "active");
    }

    #[test]
    fn an_assisted_reply_requires_resolution_and_expires_from_its_original_send_time() {
        let mut case = Case::new();
        case._scratch
            .set_more("HARNESS_NOW", &util::iso(util::now()));
        case.enable();
        let project = "git:example.test/demo/service";
        edit(
            &asks_path(&case.home),
            |all: &mut BTreeMap<String, SentAsk>| {
                all.get_mut(&ask_key(&case.task.id, &case.ask.id))
                    .unwrap()
                    .project = project.into();
                Ok(())
            },
        )
        .unwrap();
        case.reply();
        case.reply.body["resolved"] = json!(true);
        case.reply.body["project"] = json!("git:example.test/other/service");
        case.reply();
        assert_eq!(case.status()["events"], json!([]));
        case.reply.at = now() - WAIT_DAYS * DAY;
        case.reply.body["project"] = json!(project);
        case.reply();
        assert_eq!(case.status()["events"][0]["status"], "held");
        case._scratch.set_more(
            "HARNESS_NOW",
            &util::iso(util::now() + chrono::Duration::seconds(1)),
        );
        process(&case.home).unwrap();
        assert_eq!(case.status()["events"][0]["status"], "skipped");
        assert_eq!(case.status()["used"], 0);
        assert!(!case.calls.exists());
    }

    #[test]
    fn a_failed_local_retry_keeps_the_original_question_open() {
        let mut case = Case::new();
        let root = Path::new(&case.task.root);
        testutil::git(root, &["git", "add", ".harness/project.toml"]);
        testutil::git(
            root,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-qm",
                "local policy",
            ],
        );
        testutil::git(
            root,
            &[
                "git",
                "remote",
                "add",
                "origin",
                "https://example.invalid/demo/service.git",
            ],
        );
        let p = paths::Project::new(root);
        let id = assist::identity(&p);
        assist::set_check(&case.home, &p, "false").unwrap();
        case.enable();
        edit(
            &asks_path(&case.home),
            |all: &mut BTreeMap<String, SentAsk>| {
                all.get_mut(&ask_key(&case.task.id, &case.ask.id))
                    .unwrap()
                    .project = id.clone();
                Ok(())
            },
        )
        .unwrap();
        case.reply.body["resolved"] = json!(true);
        case.reply.body["project"] = json!(id);
        case.reply();
        process(&case.home).unwrap();
        let status = case.status();
        let event = &status["events"][0];
        assert_eq!(event["status"], "failed", "{status}");
        assert!(
            text_of(event, "detail").contains("local verification failed"),
            "{status}"
        );
        assert_eq!(asks::open(&case.task.id).unwrap()[0].id, case.ask.id);
        assert_eq!(tasks::load(&case.task.id).unwrap(), case.task);
        assert!(!case.calls.exists());
    }

    #[test]
    fn a_mailbox_write_failure_does_not_acknowledge_or_duplicate_the_resolution() {
        let case = Case::new();
        case.enable();
        let path = path(&case.home);
        let backup = path.with_extension("saved");
        fs::rename(&path, &backup).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(take_reply(&case.home, &case.from, &case.reply).is_err());
        fs::remove_dir(&path).unwrap();
        fs::rename(&backup, &path).unwrap();
        case.reply();
        let rows = util::read_jsonl(&asks::peer_file(&case.home));
        assert_eq!(
            rows.iter()
                .filter(|r| r["delivery"] == case.reply.id)
                .count(),
            1
        );
        assert_eq!(case.status()["events"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn interrupted_send_is_recovered_before_delivery_and_never_revives_a_withdrawal() {
        let case = Case::new();
        let state = State::load(&case.home).unwrap();
        let task = &case.task.id;
        let ask = asks::add(task, "Check the service", "bob", "", "", None).unwrap();
        let project = "git:example.invalid/demo/service";
        send_scoped(&case.home, task, &ask, "@bob", project).unwrap();
        let out = node::outgoing(&case.home)
            .into_iter()
            .find(|out| out.signed.peek::<Envelope>().unwrap().body["id"] == ask.id)
            .unwrap();
        // Simulate termination between saving the envelope, pinning its
        // recipient and marking the draft sent.
        edit(
            &asks_path(&case.home),
            |all: &mut BTreeMap<String, SentAsk>| {
                all.remove(&ask_key(task, &ask.id));
                Ok(())
            },
        )
        .unwrap();
        for _ in 0..2 {
            assert!(release_ask(&case.home, &state, &out).unwrap());
        }
        let sent = asks::load(task)
            .unwrap()
            .into_iter()
            .find(|a| a.id == ask.id)
            .unwrap();
        assert_eq!(sent.status, asks::ASKED);
        assert_eq!(sent.sent.unwrap().reference, "@bob");
        assert!(ask_delivery(&case.home, task, &ask.id).is_some());
        asks::withdraw(task, &ask.id, "no longer needed").unwrap();
        assert!(!release_ask(&case.home, &state, &out).unwrap());
    }

    #[test]
    fn a_busy_checkout_waits_without_spending_a_run_or_consuming_the_answer() {
        let case = Case::new();
        case.enable();
        case.reply();
        let key = paths::checkout(Path::new(&case.task.root));
        let guard = util::locked(
            &paths::tasks_dir().join(format!("desktop-{key}")),
            Duration::ZERO,
        )
        .unwrap();
        process(&case.home).unwrap();
        let q: Queue = load(&path(&case.home)).unwrap();
        assert_eq!(q.events[0].status, "held");
        assert_eq!(q.used, 0);
        assert_eq!(asks::open(&case.task.id).unwrap().len(), 1);
        drop(guard);
        for _ in 0..2 {
            process(&case.home).unwrap();
        }
        assert_eq!(case.status()["used"], 1);
        assert_eq!(case.status()["events"][0]["status"], "checked");
        assert_eq!(tasks::load(&case.task.id).unwrap().state, "active");
    }

    #[test]
    fn another_dependency_keeps_the_task_blocked_without_spending_a_run() {
        let case = Case::new();
        case.enable();
        asks::add(&case.task.id, "Authorize release", "lead", "", "", None).unwrap();
        case.reply();
        process(&case.home).unwrap();
        assert_eq!(case.status()["events"][0]["status"], "skipped");
        assert_eq!(case.status()["used"], 0);
        assert!(!case.calls.exists());
        assert_eq!(tasks::load(&case.task.id).unwrap().state, "blocked");
    }

    #[test]
    fn disabled_and_replaced_members_never_start_a_runner() {
        let case = Case::new();
        let mut other = case.from.clone();
        other.sign = Keys::new().unwrap().sign_public;
        assert!(take_reply(&case.home, &other, &case.reply).is_err());
        assert_eq!(case.status()["events"], json!([]));
        case.reply();
        assert_eq!(case.status()["events"][0]["status"], "skipped");
        case.enable();
        case.reply();
        process(&case.home).unwrap();
        assert!(!case.calls.exists());
        assert_eq!(case.status()["used"], 0);
    }

    #[test]
    fn withdrawn_question_is_not_reopened_by_a_late_answer() {
        let case = Case::new();
        case.enable();
        case.reply();
        asks::withdraw(&case.task.id, &case.ask.id, "superseded by a new test").unwrap();
        assert_eq!(case.status()["events"][0]["status"], "skipped");
        case.reply();
        process(&case.home).unwrap();
        assert_eq!(case.status()["events"][0]["status"], "skipped");
        assert!(!case.calls.exists());
        assert_eq!(
            asks::load(&case.task.id).unwrap()[0].status,
            asks::WITHDRAWN
        );
    }

    #[test]
    fn budget_survives_reload_and_an_interrupted_run_is_not_repeated() {
        let case = Case::new();
        assert!(desktop(
            &case.home,
            "enable_wake",
            &json!({"enabled":true,"daily_limit":0})
        )
        .is_err());
        case.enable();
        case.reply();
        edit(&path(&case.home), |q: &mut Queue| {
            q.used = 1;
            Ok(())
        })
        .unwrap();
        process(&case.home).unwrap();
        assert_eq!(case.status()["events"][0]["status"], "held");
        edit(&path(&case.home), |q: &mut Queue| {
            q.events[0].update("running", "Started");
            q.day -= 1;
            Ok(())
        })
        .unwrap();
        process(&case.home).unwrap();
        assert_eq!(case.status()["events"][0]["status"], "failed");
        assert_eq!(case.status()["used"], 0);
        assert!(!case.calls.exists());
    }
}
