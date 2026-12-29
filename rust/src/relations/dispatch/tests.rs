use super::*;
use crate::team::relations::{
    configure,
    tests::{deliver, members},
};
use crate::testutil::{self, Home};

const TARGET: &str = "git:example.test/acme/front";

fn setup() -> (Home, PathBuf, PathBuf, PathBuf) {
    let mut h = Home::new("relation-dispatch");
    let root = h.dir.path().join("front");
    testutil::repository(&root);
    testutil::git(
        &root,
        &[
            "git",
            "remote",
            "add",
            "origin",
            "https://example.test/acme/front.git",
        ],
    );
    std::fs::create_dir_all(root.join(".harness")).unwrap();
    std::fs::write(
        root.join(".harness/project.toml"),
        "[project]\nid = \"front\"\nname = \"front\"\n",
    )
    .unwrap();
    h.set_more("HARNESS_PROJECT", root.to_str().unwrap());
    let (front, a, b) = (
        h.engineer(),
        h.dir.path().join("a"),
        testutil::engineer_dir(&h.dir.path().join("b"), crate::machine::DEFAULT_NAME),
    );
    members(&[(&front, "front"), (&a, "ada"), (&b, "bob")]);
    for (name, path) in [("ada", &a), ("bob", &b)] {
        configure(&front, TARGET, name, "work").unwrap();
        configure(path, TARGET, "front", "work").unwrap();
        team::edit(&file(path), |book: &mut Book| {
            book.configure(path, TARGET, &route("front"))
        })
        .unwrap();
    }
    command("route", &route("front")).unwrap();
    (h, front, a, b)
}

fn route(name: &str) -> Value {
    json!({"project":TARGET,"member":name,"epoch":"1"})
}

fn request(kind: &str, id: &str, step: &str) -> Wait {
    Wait {
        task: "T-source".into(),
        step: step.into(),
        evidence: "private-raw-source".into(),
        fact: "F-1".into(),
        revision: "r1".into(),
        cancelled: false,
        answer: Answer::default(),
        request: Request {
            id: id.into(),
            epoch: 1,
            kind: kind.into(),
            target: Target {
                project: TARGET.into(),
                component: "orders".into(),
                resource: "cancelFee".into(),
                environment: "uat".into(),
                version: "v3".into(),
                goal: "accept a missing fee".into(),
            },
        },
    }
}

fn submit(home: &Path, w: &Wait) {
    team::edit(&file(home), |book: &mut Book| {
        book.outgoing.push(w.clone());
        Ok(())
    })
    .unwrap();
    transmit(home, w).unwrap();
    assert!(team::node::outgoing(home)
        .iter()
        .all(|m| !m.signed.body.contains("private-raw-source")));
}

fn reply(id: &str, verdict: &str) -> Value {
    json!({"id":id,"version":"v3","environment":"uat","verdict":verdict,"result":"parser checked"})
}

#[test]
fn two_sources_one_task_even_after_the_task_is_saved_without_a_receipt() {
    let (_home, front, a, b) = setup();
    let first = request("contract", "a1a1a1a1a1a1a1a1a1a1a1a1", "remove");
    let second = request("runtime", "b2b2b2b2b2b2b2b2b2b2b2b2", "test");
    submit(&a, &first);
    submit(&b, &second);
    assert_eq!(deliver(&a, &front), 1);
    let mut book: Book = team::load(&file(&front)).unwrap();
    let id = book.incoming[0].task.clone().unwrap();
    let task = tasks::load(&id).unwrap();
    assert_eq!(task.state, "queued");
    assert_ne!(tasks::get_focus(), id);
    // Restore the exact on-disk state after reservation and task creation
    // but before writing the order and sending a reply.
    book.incoming.clear();
    team::save(&file(&front), &book).unwrap();
    transmit(&a, &first).unwrap();
    assert_eq!(deliver(&b, &front), 1);
    assert_eq!(deliver(&a, &front), 1);
    let recovered: Book = team::load(&file(&front)).unwrap();
    assert_eq!(recovered.jobs.len(), 1);
    assert_eq!(recovered.incoming.len(), 2);
    assert!(recovered
        .incoming
        .iter()
        .all(|o| o.task.as_ref() == Some(&id)));
    assert_eq!(tasks::all_tasks().unwrap().len(), 1);
    assert!(command("reply", &reply(&first.request.id, "fixed")).is_err());
    command("route", &route("freeze")).unwrap();
    assert!(command("route", &route("ada")).is_err());
    assert!(command("reply", &reply(&first.request.id, "unknown")).is_err());
    assert_eq!(pending(&a, &first.task).unwrap().len(), 1);
}

#[test]
fn checks_never_create_tasks_and_only_matching_answers_release_their_own_step() {
    let (_home, front, a, b) = setup();
    let first = request("check", "aaaaaaaaaaaaaaaaaaaaaaaa", "remove");
    let mut second = request("check", "bbbbbbbbbbbbbbbbbbbbbbbb", "other");
    second.request.target.version = "v4".into();
    submit(&a, &first);
    submit(&a, &second);
    assert_eq!(deliver(&a, &front), 2);
    assert!(tasks::all_tasks().unwrap().is_empty());
    assert_eq!(pending(&a, &first.task).unwrap().len(), 2);
    assert!(command("reply", &reply(&second.request.id, "clear")).is_err());
    assert!(command("reply", &reply(&first.request.id, "fixed")).is_err());
    command("reply", &reply(&first.request.id, "unknown")).unwrap();
    assert_eq!(deliver(&front, &a), 1);
    assert_eq!(pending(&a, &first.task).unwrap().len(), 2);
    command("reply", &reply(&first.request.id, "clear")).unwrap();
    assert_eq!(deliver(&front, &a), 1);
    let need = pending(&a, &first.task).unwrap();
    assert_eq!(need.len(), 1);
    assert!(need[0].contains("other"));
    assert!(summary(&a, &first.task).contains("can resume"));
    assert!(show(&b, &first.task)
        .unwrap()
        .as_array()
        .unwrap()
        .is_empty());
    // A duplicate incoming request must not append a new order.
    transmit(&a, &second).unwrap();
    assert_eq!(deliver(&a, &front), 1);
    assert_eq!(show(&front, "").unwrap().as_array().unwrap().len(), 2);
    configure(&a, TARGET, "front", "off").unwrap();
    assert_eq!(pending(&a, &first.task).unwrap().len(), 2);
    assert!(show(&a, &first.task).unwrap()[0]["answer"].is_null());
}

#[test]
fn a_handoff_seals_one_project_and_preserves_orders_and_task_ids() {
    let (mut h, front, a, b) = setup();
    configure(&a, TARGET, "bob", "work").unwrap();
    configure(&b, TARGET, "ada", "work").unwrap();
    let w = request("contract", "afe1afe1afe1afe1afe1afe1", "remove");
    submit(&a, &w);
    assert_eq!(deliver(&a, &front), 1);
    let prior: Book = team::load(&file(&front)).unwrap();
    let original = &prior.jobs[0].task;
    let task = tasks::task_dir(original);
    let export = json!({"project":TARGET,"member":"export:bob","epoch":"2"});
    assert!(command("route", &export).is_err());
    command("route", &route("freeze")).unwrap();
    let output = command("route", &export).unwrap();
    let path = PathBuf::from(text_of(&output, "file"));
    assert!(command("route", &route("front")).is_err());
    assert!(migration::export(&front, TARGET, "ada", 2).is_err());
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(!raw.contains("cancelFee"));
    assert!(!raw.contains(original));
    let corrupt = h.dir.path().join("bad.json");
    std::fs::write(&corrupt, raw.replace("bob", "eve")).unwrap();
    assert!(migration::import(&b, TARGET, "front", 2, &corrupt).is_err());
    assert!(migration::import(&b, TARGET, "front", 3, &path).is_err());
    let active = json!({"project":TARGET,"member":"bob","epoch":"2"});
    let destination = h.dir.path().join("b");
    h.set_more("HARNESS_HOME", destination.to_str().unwrap());
    assert_eq!(paths::home(), b);
    let import = json!({"project":TARGET,"member":"import:front","epoch":"2","file":path});
    command("route", &import).unwrap();
    assert!(command("route", &import).is_err());
    // The ledger does not recreate a missing task or copy its private evidence.
    assert!(command("route", &active).is_err());
    std::fs::create_dir_all(paths::tasks_dir()).unwrap();
    std::fs::rename(task, tasks::task_dir(original)).unwrap();
    command("route", &active).unwrap();
    migration::import(&a, TARGET, "front", 2, &path).unwrap();
    team::edit(&file(&a), |book: &mut Book| {
        book.configure(&a, TARGET, &active)
    })
    .unwrap();
    assert_eq!(retry(&a, true).unwrap()["queued"], 1);
    assert_eq!(deliver(&a, &b), 1);
    let after: Book = team::load(&file(&b)).unwrap();
    assert_eq!(after.incoming.len(), 1);
    assert_eq!(after.incoming[0].request.id, w.request.id);
    assert_eq!(after.incoming[0].task.as_ref(), Some(original));
    assert_eq!(tasks::all_tasks().unwrap().len(), 1);
}

#[test]
fn independent_results_on_one_resource_share_only_the_overlap() {
    let (_home, front, a, b) = setup();
    let first = request("contract", "abababababababababababab", "fee");
    let shared = request("runtime", "bcbcbcbcbcbcbcbcbcbcbcbc", "fee");
    let mut extra = request("contract", "cdcdcdcdcdcdcdcdcdcdcdcd", "report");
    extra.request.target.goal = "show a placeholder in the audit export".into();
    submit(&a, &first);
    submit(&b, &shared);
    submit(&b, &extra);
    assert_eq!(deliver(&a, &front), 1);
    assert_eq!(deliver(&b, &front), 2);
    let book: Book = team::load(&file(&front)).unwrap();
    assert_eq!(book.incoming.len(), 3);
    assert_eq!(book.jobs.len(), 2);
    assert_eq!(tasks::all_tasks().unwrap().len(), 2);
}

#[test]
fn a_step_needs_all_its_replies_and_cancelled_intents_never_leave_the_queue() {
    let (_home, front, a, _b) = setup();
    let first = request("check", "abababababababababababab", "remove");
    let mut second = request("check", "bebebebebebebebebebebebe", "remove");
    second.request.target.resource = "currency".into();
    submit(&a, &first);
    submit(&a, &second);
    assert_eq!(deliver(&a, &front), 2);
    command("reply", &reply(&first.request.id, "clear")).unwrap();
    assert_eq!(deliver(&front, &a), 1);
    let view = show(&a, "T-source").unwrap();
    assert_eq!(view[0]["resumed"], false);
    assert_eq!(view[1]["resumed"], false);
    assert!(!summary(&a, "T-source").contains("can resume"));
    command("reply", &reply(&second.request.id, "clear")).unwrap();
    assert_eq!(deliver(&front, &a), 1);
    assert_eq!(show(&a, "T-source").unwrap()[0]["resumed"], true);
    let third = request("check", "bcbcbcbcbcbcbcbcbcbcbcbc", "other");
    submit(&a, &third);
    team::edit(&file(&a), |book: &mut Book| {
        book.outgoing.last_mut().unwrap().cancelled = true;
        Ok(())
    })
    .unwrap();
    assert_eq!(deliver(&a, &front), 0);
}

#[test]
fn unassigned_work_waits_and_local_receiver_uses_the_same_reservations() {
    let (_home, front, _a, _b) = setup();
    let root = paths::require_project(None, true).unwrap().root;
    let task = tasks::create(
        &root,
        Some(&root),
        "Update consumer",
        "verify",
        "",
        None,
        true,
        &["check"],
        &[],
        &[],
        Some(false),
    )
    .unwrap();
    team::edit(&file(&front), |book: &mut Book| {
        book.routes.clear();
        Ok(())
    })
    .unwrap();
    let mut data = json!({"project":TARGET,"task":task.id,"kind":"check","version":"v3","environment":"uat",
        "resource":"cancelFee","goal":"is the field required?","step":"remove","fact":"F-1","revision":"rev1","component":"orders"});
    let first = command("request", &data).unwrap();
    assert_eq!(first["routed"], false);
    assert_eq!(pending(&front, &task.id).unwrap().len(), 1);
    assert!(team::node::outgoing(&front).is_empty());
    command("route", &route("front")).unwrap();
    assert_eq!(retry(&front, true).unwrap()["queued"], 1);
    let id = first["id"].as_str().unwrap();
    command("reply", &reply(id, "clear")).unwrap();
    assert!(pending(&front, &task.id).unwrap().is_empty());
    data["revision"] = json!("rev2");
    let second = command("request", &data).unwrap();
    assert_ne!(second["id"], id);
    assert_eq!(pending(&front, &task.id).unwrap().len(), 1);
    data["kind"] = json!("contract");
    data["evidence"] = json!("local-evidence");
    data["goal"] = json!("accept missing fee");
    let fix = command("request", &data).unwrap();
    assert_eq!(fix["queued"], true);
    assert_eq!(pending(&front, &task.id).unwrap().len(), 1);
    assert_eq!(command("request", &data).unwrap()["id"], fix["id"]);
    data["component"] = json!("billing");
    data["fact"] = json!("F-2");
    command("request", &data).unwrap();
    let b: Book = team::load(&file(&front)).unwrap();
    assert_eq!(b.jobs.len(), 2);
    assert!(team::node::outgoing(&front).is_empty());
}
