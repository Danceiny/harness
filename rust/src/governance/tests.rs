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
