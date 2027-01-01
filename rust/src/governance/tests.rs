use super::*;
use crate::testutil::Home;
use std::fs;

fn setup() -> Home {
    let mut home = Home::new("gov-");
    let root = home.dir.path().join("person");
    fs::create_dir_all(&root).unwrap();
    home.set_more("HOME", root.to_str().unwrap());
    home.set_more("HARNESS_DRIVEN", "");
    home.set_more("HARNESS_DELEGATED", "");
    home.set_more("HARNESS_HUMAN_CHANNEL", "test");
    fs::create_dir_all(home.engineer()).unwrap();
    fs::write(
        home.engineer().join("engineer.toml"),
        "[auth]\nchannels = [\"test\"]\n",
    )
    .unwrap();
    command("enable", "").unwrap();
    home
}
fn task(id: &str, project: &str) -> Task {
    let root = paths::user_home().join(project);
    fs::create_dir_all(root.join(".harness")).unwrap();
    fs::write(
        root.join(".harness/project.toml"),
        format!("[project]\nid=\"{project}\"\n"),
    )
    .unwrap();
    let mut t:Task=decode(json!({"id":id,"title":format!("change {id}"),"root":root,"state":"queued",
        "goal":"resolve duplicate work","dod":[{"id":"D1","text":format!("accept {id}"),"status":"open"}]})).unwrap();
    tasks::save(&mut t).unwrap();
    t
}
fn proposal(kind: &str, group: &[&str]) -> Value {
    let s = scheduler::scan(&json!({"tasks":group})).unwrap();
    json!({"kind":kind,"tasks":group,"versions":s["versions"],"reason":"same action, original checks stay independent"})
}
#[test]
fn execution_is_shared_but_acceptance_and_later_evidence_are_not() {
    let _home = setup();
    let mut a = task("T-a", "app");
    let mut b = task("T-b", "app");
    let mut c = task("T-accept", "app");
    c.needs.push(b.id.clone());
    tasks::save(&mut c).unwrap();
    let request = proposal("merge", &["T-a", "T-b"]);
    let op = review(&request).unwrap();
    assert_eq!(op, review(&request).unwrap());
    assert_eq!(read().unwrap().operations.len(), 1);
    let all = tasks::all_tasks().unwrap();
    assert!(tasks::is_ready(&a, &all));
    assert!(!tasks::is_ready(&b, &all));
    assert!(!tasks::is_ready(&c, &all));
    assert!(tasks::focus(&mut b, "").is_err());
    let lease = claim(&a.id).unwrap();
    assert!(claim(&a.id).is_err());
    assert!(claim(&b.id).is_err());
    drop(lease);
    b.dod[0].evidence = "E-later".into();
    tasks::save(&mut b).unwrap();
    a.state = "done".into();
    tasks::save(&mut a).unwrap();
    let all = tasks::all_tasks().unwrap();
    assert!(tasks::is_ready(&b, &all));
    assert!(!tasks::is_ready(&c, &all));
    assert!(undo(&json!({"id":op["id"],"revision":"old"})).is_err());
    undo(&op).unwrap();
    undo(&op).unwrap();
    assert_eq!(tasks::load("T-b").unwrap().dod[0].evidence, "E-later");
    assert_eq!(tasks::load("T-b").unwrap().dod[0].status, "open");
    assert_eq!(tasks::load("T-accept").unwrap().needs, vec!["T-b"]);
    assert!(!review(&request).unwrap()["active"].as_bool().unwrap());
}
#[test]
fn stale_reviews_conflicts_cycles_and_malformed_ledgers_fail_closed() {
    let _home = setup();
    let mut a = task("T-a", "app");
    let mut b = task("T-b", "app");
    let old = proposal("merge", &["T-a", "T-b"]);
    crate::handoff::checkpoint(&b, "later instruction").unwrap();
    assert!(review(&old).is_err());
    b.needs.push(a.id.clone());
    tasks::save(&mut b).unwrap();
    assert!(review(&proposal("merge", &["T-a", "T-b"])).is_err());
    a.needs.push(a.id.clone());
    tasks::save(&mut a).unwrap();
    assert!(review(&proposal("merge", &["T-a", "T-b"])).is_err());
    assert!(review(&proposal("related", &["T-a", "T-b"])).is_ok());
    fs::write(path(), "{").unwrap();
    assert!(claim(&a.id).is_err());
    assert!(command("overview", "").is_err());
    assert_eq!(fs::read_to_string(path()).unwrap(), "{");
}
#[test]
fn active_work_gets_an_immediate_warning_and_revalidation_after_release() {
    let _home = setup();
    let mut a = task("T-a", "app");
    let b = task("T-b", "app");
    tasks::set_state(&mut a, "active", "test", None).unwrap();
    let op = review(&proposal("merge", &["T-a", "T-b"])).unwrap();
    assert_eq!(op["kind"], "deferred");
    for t in [&a, &b] {
        assert!(notice(Some(t), false).unwrap().contains("Coordinate now"));
    }
    assert!(admit("T-b").is_ok());
    tasks::set_state(&mut a, "paused", "test", None).unwrap();
    command("tick", r#"{"import":false}"#).unwrap();
    assert_eq!(read().unwrap().operations[0].kind, "merge");
    assert!(admit("T-b").is_err());
    assert!(undo(&op).is_err());
}
#[test]
fn an_edit_during_coordination_requests_another_decision() {
    let _home = setup();
    let mut a = task("T-a", "app");
    task("T-b", "app");
    tasks::set_state(&mut a, "active", "test", None).unwrap();
    review(&proposal("merge", &["T-a", "T-b"])).unwrap();
    a.goal = "new goal".into();
    tasks::set_state(&mut a, "paused", "test", None).unwrap();
    command("tick", r#"{"import":false}"#).unwrap();
    assert!(!read().unwrap().operations[0].active);
    assert!(admit("T-b").is_ok());
    assert_eq!(read().unwrap().pending.len(), 2);
}

#[test]
fn compact_is_bounded_and_revocable_and_methods_require_independent_sources() {
    let _home = setup();
    let mut a = task("T-a", "alpha");
    let b = task("T-b", "alpha");
    let mut c = task("T-c", "beta");
    let merge = review(&proposal("merge", &["T-a", "T-b"])).unwrap();
    let mut summary = proposal("compact", &["T-a"]);
    summary["text"] = json!("look here ".repeat(100));
    review(&summary).unwrap();
    assert!(brief(&a, 800).join("").contains("look here"));
    assert!(!brief(&b, 800).join("").contains("look here"));
    let constrained = scheduler::scan(&json!({"tasks":["T-a"],"budget":48})).unwrap();
    assert!(constrained["tasks"][0]["recall"][0].as_str().unwrap().len() < 135);
    undo(&merge).unwrap();
    assert!(!brief(&a, 800).join("").contains("look here"));
    a.from_session = Some(tasks::SourceSession {
        agent: "codex".into(),
        id: "incident1".into(),
    });
    c.from_session = a.from_session.clone();
    tasks::save(&mut a).unwrap();
    tasks::save(&mut c).unwrap();
    let general = || {
        let mut p = proposal("learn", &["T-a", "T-c"]);
        p["scope"] = json!("general");
        p["method"] = json!("replay");
        p["text"] = json!("private-business-name");
        p
    };
    assert!(review(&general()).is_err());
    c.from_session.as_mut().unwrap().id = "incident2".into();
    tasks::save(&mut c).unwrap();
    review(&general()).unwrap();
    let line = brief(&b, 1200).join("");
    assert!(line.contains("Replay"));
    assert!(!line.contains("private-business-name"));
    crate::handoff::checkpoint(&a, "counterexample").unwrap();
    assert!(!brief(&b, 1200).join("").contains("Replay"));
    assert_eq!(overview().unwrap()["knowledge"], json!([]));
}

/// What another agent reported, filed as the human's before harness knew a report, binds no task and is no event of its own.
#[test]
fn a_report_is_neither_a_constraint_nor_an_original_event() {
    let _home = setup();
    let (a, c) = (task("T-a", "alpha"), task("T-c", "beta"));
    let says = |task: &Task, text: &str| {
        let project = crate::paths::Project::new(std::path::Path::new(&task.root));
        let id = crate::inbox::file_as_before(&project, text, "");
        crate::inbox::triage_as_before(&id, "feedback", &task.id, "", "");
    };
    let constraints = || {
        let seen = scheduler::scan(&json!({"tasks":["T-a"]})).unwrap();
        seen["tasks"][0]["constraints"].clone()
    };
    let general = || {
        let mut p = proposal("learn", &["T-a", "T-c"]);
        p["scope"] = json!("general");
        p["method"] = json!("replay");
        p["text"] = json!("text");
        review(&p)
    };
    says(
        &a,
        "<agent-message from=\"a0c3\">\nKeep the old column.\n</agent-message>",
    );
    says(
        &c,
        "<agent-message from=\"b1\">\nRename nothing.\n</agent-message>",
    );
    assert_eq!(constraints(), json!([]));
    assert!(general().is_err());
    says(&a, "Keep the old column.");
    says(&c, "Rename nothing.");
    assert_eq!(constraints().as_array().unwrap().len(), 1);
    assert_eq!(constraints()[0]["text"], "Keep the old column.");
    general().unwrap();
}

#[test]
fn small_batches_resume_without_resubmitting_unchanged_work() {
    let mut home = setup();
    task("T-a", "alpha");
    task("T-b", "beta");
    let tick = || command("tick", r#"{"limit":1,"import":false}"#).unwrap();
    assert_eq!(tick()["pending"], 1);
    assert_eq!(tick()["pending"], 2);
    review(&proposal("separate", &["T-a", "T-b"])).unwrap();
    assert_eq!(tick()["pending"], 0);
    assert_eq!(tick()["pending"], 0);
    command("pause", "").unwrap();
    assert_eq!(tick()["paused"], true);
    assert!(review(&proposal("separate", &["T-a"])).is_err());
    assert_eq!(overview().unwrap()["stats"]["projects"], 2);
    home.set_more("HARNESS_DRIVEN", "1");
    assert!(command("enable", "").is_err());
    home.set_more("HARNESS_DRIVEN", "");
    home.set_more("HARNESS_ENGINEER", "second");
    assert!(!enabled());
    assert_eq!(overview().unwrap()["stats"]["tasks"], 0);
}

fn decide_queue(id: &str, scope: &str, until: Option<util::Moment>) -> Value {
    let mut r = proposal("queue", &[id]);
    r["scope"] = json!(scope);
    r["until"] = json!(until.map(util::iso));
    review(&r).unwrap()
}

#[test]
fn old_work_keeps_its_own_checks_and_only_the_remaining_action_is_offered() {
    let _home = setup();
    let now = util::now();
    let later = now + chrono::Duration::days(3);
    // An old design and a follow-up, a shipped UI, research, a real defect, three
    // proposals, two implementation receipts, two watches and a custom follow-up.
    let mut rows = vec![];
    for n in 1..=13 {
        let mut t = task(&format!("T-item-{n}"), "app");
        t.deadline = Some(util::iso(later));
        match n {
            1 | 9 | 10 => t.dod[0].status = "attested".into(),
            4 => t.goal = "Discussion only".into(),
            7 | 8 => t.dod[0].text = "仅规划，不执行".into(),
            11 | 12 => t.title = format!("Watch: signal {n}"),
            _ => {}
        }
        tasks::save(&mut t).unwrap();
        rows.push(t);
    }
    for n in [2, 3, 4, 6, 8] {
        decide_queue(&format!("T-item-{n}"), "review", None);
    }
    decide_queue("T-item-13", "wait", Some(later));
    let queue = Queue::load(now);
    let scan =
        scheduler::scan(&json!({"tasks":rows.iter().map(|t| &t.id).collect::<Vec<_>>() })).unwrap();
    let board = crate::snapshot::board_view(true).unwrap();
    assert_eq!(
        overview().unwrap()["stats"]["queue"],
        json!({"review":8,"plan":1,"execute":1,"wait":3})
    );
    let wanted = [
        "review", "review", "review", "review", "execute", "review", "plan", "review", "review",
        "review", "wait", "wait", "wait",
    ];
    for ((t, expected), scanned) in rows
        .iter()
        .zip(wanted)
        .zip(scan["tasks"].as_array().unwrap())
    {
        let shown = board["open"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == t.id)
            .unwrap();
        assert_eq!(shown["queue_action"], expected, "{}", t.id);
        assert_eq!(scanned["queue_action"], expected);
        assert_eq!(queue.eligible(t, &rows), expected == "execute");
        assert_eq!(tasks::load(&t.id).unwrap(), *t);
        if expected == "wait" {
            assert_eq!(shown["queue_until"], util::iso(later));
            let due = Queue::load(later);
            assert!(due.eligible(t, &rows));
            let mut row = json!({});
            due.annotate(t, &rows, &mut row);
            assert_eq!(row["queue_action"], "observe");
        }
    }
    assert!(claim("T-item-13").is_err());
    assert!(claim("T-item-5").is_ok());
}

#[test]
fn withdrawn_changed_or_incompatible_queue_decisions_cannot_grant_work() {
    let _home = setup();
    let t = task("T-item", "demo");
    let action =
        || scheduler::scan(&json!({"tasks":[t.id]})).unwrap()["tasks"][0]["queue_action"].clone();
    let mut request = proposal("queue", &[&t.id]);
    request["scope"] = json!("execute");
    assert!(review(&request).is_err());
    request["scope"] = json!("wait");
    assert!(review(&request).is_err());
    request["until"] = json!("garbage");
    assert!(review(&request).is_err());
    let op = decide_queue(&t.id, "plan", None);
    assert_eq!(action(), "plan");
    assert!(claim(&t.id).is_err());
    crate::handoff::checkpoint(&t, "The original instruction changed").unwrap();
    assert_eq!(action(), "confirm");
    assert!(claim(&t.id).is_err());
    undo(&op).unwrap();
    assert_eq!(action(), "execute");
    let claim_guard = claim(&t.id).unwrap();
    request = proposal("queue", &[&t.id]);
    request["scope"] = json!("confirm");
    assert!(review(&request).is_err());
    drop(claim_guard);
    review(&request).unwrap();
    assert_eq!(action(), "confirm");
}

#[test]
fn a_watch_observes_the_later_of_its_original_and_reviewed_windows() {
    let _home = setup();
    let now = util::now();
    for (id, original, reviewed) in [("T-earlier", 2, 1), ("T-later", 1, 2)] {
        let mut t = task(id, "app");
        t.title = "Watch: check feedback".into();
        t.deadline = Some(util::iso(now + chrono::Duration::days(original)));
        tasks::save(&mut t).unwrap();
        decide_queue(id, "wait", Some(now + chrono::Duration::days(reviewed)));
        let all = tasks::all_tasks().unwrap();
        assert!(!Queue::load(now + chrono::Duration::days(1)).eligible(&t, &all));
        assert!(Queue::load(now + chrono::Duration::days(2)).eligible(&t, &all));
    }
}

#[test]
fn manual_inspection_cannot_lift_a_watch_or_an_explicit_restriction() {
    let _home = setup();
    let later = util::now() + chrono::Duration::days(1);
    for (id, action) in [
        ("T-watch", "wait"),
        ("T-plan", "plan"),
        ("T-review", "review"),
    ] {
        let mut t = task(id, "app");
        t.title = "Watch: revisit usage".into();
        t.deadline = Some(util::iso(later));
        tasks::save(&mut t).unwrap();
        if action != "wait" {
            decide_queue(id, action, None);
            assert!(!Queue::load(later).eligible(&t, &tasks::all_tasks().unwrap()));
        }
        tasks::focus(&mut t, "").unwrap();
        assert_eq!(t.state, "active");
        assert!(claim(id).is_err());
        let mut row = json!({});
        Queue::load(util::now()).annotate(&t, &tasks::all_tasks().unwrap(), &mut row);
        assert_eq!(row["queue_action"], action);
    }
}

#[test]
fn a_review_does_not_hide_the_executable_member_of_a_shared_action() {
    let _home = setup();
    let a = task("T-a", "app");
    let b = task("T-b", "app");
    let group = review(&proposal("merge", &[&a.id, &b.id])).unwrap();
    let hold = decide_queue(&a.id, "review", None);
    let info = overview().unwrap();
    let shared = info["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == group["id"])
        .unwrap();
    assert_eq!(shared["leader"], b.id);
    assert_eq!(info["stats"]["queue"], json!({"review":1,"execute":1}));
    assert!(claim(&a.id).is_err());
    assert!(claim(&b.id).is_ok());
    undo(&hold).unwrap();
    assert!(claim(&a.id).is_ok());
    assert!(claim(&b.id).is_err());
}

#[test]
fn a_queued_delegate_is_not_offered_to_a_second_session() {
    let _home = setup();
    let mut t = task("T-delegated", "app");
    let all = tasks::all_tasks().unwrap();
    let q = Queue::load(util::now());
    let worker = claim(&t.id).unwrap();
    assert!(!q.eligible(&t, &all));
    assert!(tasks::focus(&mut t, "").is_err());
    drop(worker);
    assert!(q.eligible(&t, &all));
    tasks::focus(&mut t, "").unwrap();
}

#[test]
fn corrupt_records_are_reported_in_gaps_by_scan_and_overview() {
    let _home = setup();
    let good = task("T-good", "app");
    // A record with the wrong id in its directory, one with an unknown state, and one whose
    // JSON cannot be read.
    let mismatch = task("T-mismatch", "app");
    let mut wrong = mismatch.clone();
    wrong.id = "T-elsewhere".into();
    fs::write(
        tasks::task_dir(&mismatch.id).join(tasks::TASK_FILE),
        serde_json::to_vec(&wrong).unwrap(),
    )
    .unwrap();
    let mut odd = task("T-odd", "app");
    odd.state = "someday".into();
    tasks::save(&mut odd).unwrap();
    let broken = tasks::task_dir("T-broken");
    fs::create_dir_all(&broken).unwrap();
    fs::write(broken.join(tasks::TASK_FILE), "{").unwrap();

    let scan = scheduler::scan(&json!({"all":true,"limit":10})).unwrap();
    assert_eq!(scan["tasks"].as_array().unwrap().len(), 1, "{scan}");
    let gaps: Vec<&str> = scan["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g.as_str().unwrap())
        .collect();
    assert_eq!(gaps.len(), 3, "{gaps:?}");
    assert!(gaps.iter().any(|g| *g == "T-broken: unreadable task record: is not valid JSON (EOF while parsing an object at line 1 column 1)"), "{gaps:?}");
    assert!(
        gaps.contains(&"T-mismatch: task record id does not match its directory"),
        "{gaps:?}"
    );
    assert!(
        gaps.contains(&"T-odd: unknown task state: someday"),
        "{gaps:?}"
    );
    let home = paths::home().display().to_string();
    assert!(gaps.iter().all(|g| !g.contains(&home)), "{gaps:?}");

    let info = overview().unwrap();
    assert_eq!(info["stats"]["tasks"], 1, "{info}");
    assert_eq!(info["gaps"], scan["gaps"]);
    assert!(info["notices"]
        .as_array()
        .unwrap()
        .contains(&json!(gaps[0])));
    assert_eq!(tasks::load(&good.id).unwrap().id, "T-good");
}

#[test]
fn batch_project_snapshot_idempotency_policy_and_recovery() {
    let mut home = setup();
    let bin = home.dir.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    home.set_more("PATH", bin.to_str().unwrap());
    task("T-alpha", "alpha");
    task("T-beta", "beta");
    task("T-gamma", "gamma");
    let start = json!({"command":"start","project":"alpha","request_id":"one"});
    assert!(jobs::command(&start).is_err());
    let mut policy = json!({"command":"policy","project":"*","policy":{"enabled":true,"daily_tokens":300000,"validation_tokens":70000,"mode":"manual","interval_minutes":10}});
    assert!(jobs::command(&policy).is_err());
    util::atomic_write(&bin.join("claude"), "#!/bin/sh\nexit 1\n", 0o700).unwrap();
    jobs::command(&policy).unwrap();
    policy["project"] = json!("gamma");
    policy["policy"]["enabled"] = json!(false);
    jobs::command(&policy).unwrap();
    let a = jobs::command(&start).unwrap();
    assert_eq!(a, jobs::command(&start).unwrap());
    assert_eq!(a["items"].as_array().unwrap().len(), 1);
    assert_eq!(a["items"][0]["task"], "T-alpha");
    let all = jobs::command(&json!({"command":"start","project":"*","request_id":"two"})).unwrap();
    assert_eq!(all["items"].as_array().unwrap().len(), 1);
    assert_eq!(all["items"][0]["task"], "T-beta");
    let pause = json!({"command":"pause","id":a["id"],"revision":1});
    assert_eq!(jobs::command(&pause).unwrap()["state"], "paused");
    assert!(jobs::command(&pause).is_err());
    assert_eq!(
        jobs::command(&json!({"command":"resume","id":a["id"],"revision":2})).unwrap()["state"],
        "queued"
    );
    assert_eq!(
        jobs::command(&json!({"command":"stop","id":a["id"],"revision":3})).unwrap()["state"],
        "stopped"
    );
    assert_eq!(overview().unwrap()["jobs"]["batches"][0]["state"], "queued");
}
