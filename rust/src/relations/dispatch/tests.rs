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
        fact: String::new(),
        revision: "r1".into(),
        cancelled: false,
        withdrawn: false,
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
    let local = request("check", "abcdefabcdefabcdefabcdef", "also-local");
    submit(&b, &local);
    assert_eq!(deliver(&b, &front), 1);
    configure(&b, TARGET, "ada", "off").unwrap();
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
    // The successor can answer its own inquiry. The other requester
    // is hidden until a fresh grant authorizes collaboration.
    assert_eq!(show(&b, "").unwrap().as_array().unwrap().len(), 1);
    assert!(command("reply", &reply(&w.request.id, "unknown")).is_err());
    command("reply", &reply(&local.request.id, "clear")).unwrap();
    assert!(pending(&b, &local.task).unwrap().is_empty());
    configure(&b, TARGET, "ada", "work").unwrap();
    migration::import(&a, TARGET, "front", 2, &path).unwrap();
    team::edit(&file(&a), |book: &mut Book| {
        book.configure(&a, TARGET, &active)
    })
    .unwrap();
    assert_eq!(retry(&a, true).unwrap()["queued"], 1);
    assert_eq!(deliver(&a, &b), 1);
    let after: Book = team::load(&file(&b)).unwrap();
    assert_eq!(after.incoming.len(), 2);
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
    let p = paths::Project::new(root.clone());
    let rev = super::super::impact::revision(&p).unwrap();
    let fact = super::super::edit(&front, |s| {
        s.add(super::super::Fact {
            subject: TARGET.into(),
            object: "git:example.test/acme/back".into(),
            kind: "api".into(),
            confidence: "observed".into(),
            evidence: "parser".into(),
            ..Default::default()
        })
    })
    .unwrap()
    .0;
    let mut data = json!({"project":TARGET,"task":task.id,"kind":"check","version":"v3","environment":"uat",
        "resource":"cancelFee","goal":"is the field required?","step":"remove","fact":fact.id,"revision":rev,"component":"orders"});
    let first = command("request", &data).unwrap();
    assert_eq!(first["routed"], false);
    assert_eq!(pending(&front, &task.id).unwrap().len(), 1);
    assert!(team::node::outgoing(&front).is_empty());
    command("route", &route("front")).unwrap();
    assert_eq!(retry(&front, true).unwrap()["queued"], 1);
    let id = first["id"].as_str().unwrap();
    command("reply", &reply(id, "clear")).unwrap();
    assert!(pending(&front, &task.id).unwrap().is_empty());
    testutil::git(
        &root,
        &[
            "git",
            "-c",
            "user.email=a@example.org",
            "-c",
            "user.name=Fixture",
            "commit",
            "--allow-empty",
            "-qm",
            "new revision",
        ],
    );
    assert_eq!(show(&front, &task.id).unwrap()[0]["resumed"], false);
    assert!(!summary(&front, &task.id).contains("can resume"));
    assert_eq!(pending(&front, &task.id).unwrap().len(), 1);
    data["revision"] = json!(super::super::impact::revision(&p).unwrap());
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

#[test]
fn recurring_demand_starts_new_rounds_but_replays_and_handoff_keep_original_ids() {
    let (_h, front, _a, b) = setup();
    configure(&b, TARGET, "ada", "work").unwrap();
    let path = file(&front);
    let mut book: Book = team::load(&path).unwrap();
    let root = book.route(TARGET).unwrap().root.clone().unwrap();
    let sign = work_peer(&front, TARGET, "ada").unwrap().sign;
    let mut rounds = vec![];
    for state in ["done", "cancelled", "integrated", "queued"] {
        let mut req = request("contract", "ignored", "fee").request;
        req.id = util::random_hex(12).unwrap();
        let order = book
            .accept(&path, &root, "ada", &sign, req.clone())
            .unwrap();
        let id = order.task.unwrap();
        assert!(!rounds.iter().any(|(_, earlier)| earlier == &id));
        let mut current = tasks::load(&id).unwrap();
        tasks::set_state(&mut current, state, "regression fixture", None).unwrap();
        rounds.push((req, id));
    }
    for (req, expected) in &rounds {
        let replay = book
            .accept(&path, &root, "ada", &sign, req.clone())
            .unwrap();
        assert_eq!(replay.task.as_ref(), Some(expected));
    }
    let duplicate = request("runtime", "abcdabcdabcdabcdabcdabcd", "test").request;
    let reused = book.accept(&path, &root, "ada", &sign, duplicate).unwrap();
    assert_eq!(reused.task.as_ref(), Some(&rounds[3].1));
    assert_eq!(book.jobs.len(), 4);
    assert_eq!(tasks::all_tasks().unwrap().len(), 4);
    team::save(&path, &book).unwrap();
    command("route", &route("freeze")).unwrap();
    let archive = migration::export(&front, TARGET, "bob", 2).unwrap();
    migration::import(
        &b,
        TARGET,
        "front",
        2,
        Path::new(archive["file"].as_str().unwrap()),
    )
    .unwrap();
    let moved: Book = team::load(&file(&b)).unwrap();
    assert_eq!(moved.jobs.len(), 4);
    for ((request, task), job) in rounds.iter().zip(&moved.jobs) {
        assert_eq!(job.task, *task);
        let order = moved
            .incoming
            .iter()
            .find(|o| o.request.id == request.id)
            .unwrap();
        assert_eq!(order.task.as_ref(), Some(task));
    }
}

#[test]
fn simultaneous_senders_compete_for_one_reservation() {
    let (_h, front, ada, bob) = setup();
    let one = request("contract", "dadaaaaaaaaaaaaaaaaaaaaa", "remove");
    let two = request("runtime", "dbbbbbbbbbbbbbbbbbbbbbbb", "accept");
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for (source, wait, name) in [(&ada, &one, "ada"), (&bob, &two, "bob")] {
            let barrier = &barrier;
            let front = &front;
            let project = TARGET;
            let id = wait.request.id.clone();
            let body = json!({"action":"request","id":id,"epoch":"1","kind":wait.request.kind,"target":wait.request.target});
            assert!(work_peer(source, project, "front").is_ok());
            scope.spawn(move || {
                barrier.wait();
                receive(front, name, project, &body).unwrap();
            });
        }
    });
    let book: Book = team::load(&file(&front)).unwrap();
    assert_eq!(book.jobs.len(), 1);
    assert_eq!(book.incoming.len(), 2);
    assert_eq!(tasks::all_tasks().unwrap().len(), 1);
    assert_eq!(
        book.incoming[0].answer.dispatch,
        book.incoming[1].answer.dispatch
    );
}

#[test]
fn explicit_withdrawal_is_not_a_reply_for_a_sibling_on_the_same_step() {
    let (_h, front, ada, _bob) = setup();
    let first = request("check", "eaeaeaeaeaeaeaeaeaeaeaea", "remove");
    let second = request("check", "fbfbfbfbfbfbfbfbfbfbfbfb", "remove");
    submit(&ada, &first);
    submit(&ada, &second);
    assert_eq!(deliver(&ada, &front), 2);
    command("reply", &reply(&first.request.id, "clear")).unwrap();
    assert_eq!(deliver(&front, &ada), 1);
    team::edit(&file(&ada), |book: &mut Book| {
        book.outgoing[1].cancelled = true;
        book.outgoing[1].withdrawn = true;
        Ok(())
    })
    .unwrap();
    assert!(!summary(&ada, "T-source").contains("can resume"));
    assert_eq!(show(&ada, "T-source").unwrap()[0]["resumed"], false);
}

#[test]
fn replaying_a_sibling_in_either_order_cannot_replace_a_withdrawal() {
    let (_h, front, _, _) = setup();
    let root = paths::require_project(None, true).unwrap().root;
    let task = tasks::create(
        &root,
        Some(&root),
        "Review scopes",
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
    for (step, goals) in [("one", ["A", "B"]), ("two", ["B", "A"])] {
        let ask = |goal: &str| {
            command(
                "request",
                &json!({"project":TARGET,"task":task.id,"step":step,"goal":goal,
        "kind":"check","version":"v3","environment":"uat","resource":"cancelFee"}),
            )
            .unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let ids = goals.map(ask);
        let a = &ids[usize::from(goals[0] == "B")];
        let b = &ids[usize::from(goals[0] == "A")];
        command("reply", &reply(b, "clear")).unwrap();
        command("cancel", &json!({"id":a})).unwrap();
        assert_eq!(&ask("B"), b);
        let view = show(&front, &task.id).unwrap();
        assert_eq!(
            view.as_array()
                .unwrap()
                .iter()
                .find(|row| row["id"] == b.as_str())
                .unwrap()["resumed"],
            false
        );
        assert!(pending(&front, &task.id)
            .unwrap()
            .iter()
            .any(|line| line.contains(a)));
        assert!(summary(&front, &task.id).contains("reassess before resuming"));
        let fresh = ask("A");
        assert_ne!(fresh, *a);
        assert_eq!(pending(&front, &task.id).unwrap().len(), 1);
        command("reply", &reply(&fresh, "clear")).unwrap();
        assert!(pending(&front, &task.id).unwrap().is_empty());
    }
}
