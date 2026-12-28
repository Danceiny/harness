use super::*;
use crate::testutil::Home;

fn request(revision: u64) -> Value {
    json!({"op":"worker.enqueue","host":"demo","session":"a","question":"q",
        "source":format!("evidence-{revision}"),"revision":revision})
}

#[test]
fn offline_merge_preserves_major_and_ignores_late_revisions() {
    let scratch = Home::new("followup-merge-");
    let dir = scratch.dir.path();
    for revision in [1, 3, 2, 4] {
        let req = request(revision);
        assert_eq!(handle(dir, &req).unwrap()["started"], false);
        assert_eq!(enqueue(dir, &req).unwrap()["duplicate"], true);
        run_one(dir, 10, |event| {
            assert_eq!(event["action"], "verify");
            json!({"status":"verified","major":revision==2})
        })
        .unwrap();
    }
    let mut inbox = request(1);
    inbox["op"] = json!("worker.inbox");
    let items = handle(dir, &inbox).unwrap();
    assert_eq!(items["items"][0]["state"], "merged");
    assert_eq!(items["items"][1]["state"], "saved");
    assert_eq!(items["items"][3]["changes"], 3);
    inbox["session"] = json!("b");
    assert_eq!(handle(dir, &inbox).unwrap()["items"], json!([]));
    for _ in 0..2 {
        run_one(dir, 10, |event| {
            assert_eq!(event["action"], "deliver");
            assert_eq!(event["session"], "a");
            json!({"status":"offline"})
        })
        .unwrap();
    }
    assert!(!run_one(dir, 20, |_| unreachable!()).unwrap());
    run_one(dir, 50, |_| json!({"status":"denied"})).unwrap();
    run_one(dir, 50, |_| json!({"status":"accepted"})).unwrap();
    run_one(dir, 90, |event| {
        assert_eq!(event["action"], "receipt");
        json!({"status":"shown"})
    })
    .unwrap();
    assert!(!run_one(dir, 200, |_| unreachable!()).unwrap());
}

#[test]
fn crash_recovery_checks_receipt_and_drops_expired_claim() {
    let home = Home::new("followup-lease-");
    let dir = home.dir.path();
    enqueue(dir, &request(1)).unwrap();
    run_one(dir, 1, |_| {
        assert!(!run_one(dir, 2, |_| unreachable!()).unwrap());
        run_one(dir, 65, |_| json!({"status":"verified","major":false})).unwrap();
        json!({"status":"denied"})
    })
    .unwrap();
    run_one(dir, 66, |e| {
        assert_eq!(e["action"], "deliver");
        Value::Null
    })
    .unwrap();
    run_one(dir, 100, |e| {
        assert_eq!(e["action"], "receipt");
        json!({"status":"shown"})
    })
    .unwrap();
    assert!(!run_one(dir, 200, |_| unreachable!()).unwrap());
}

#[test]
fn trusted_adapter_process_and_scheduler() {
    use std::os::unix::fs::PermissionsExt;
    let home = Home::new("followup-adapter-");
    let dir = home.dir.path();
    let mut req = request(1);
    req["command"] = json!("false");
    enqueue(dir, &req).unwrap();
    assert_eq!(tick(dir).unwrap()["adapter"], "missing");
    let path = dir.join("adapter");
    std::fs::write(
        &path,
        r#"#!/bin/sh
case "$HARNESS_FOLLOWUP" in
*verify*) echo '{"status":"verified","major":false}' ;;
*deliver*) echo '{"status":"shown"}' ;;
*) exit 1 ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(tick(dir).unwrap()["processed"], 2);
    assert_eq!(tick(dir).unwrap()["processed"], 0);
    let config =
        schedule::render(Path::new("/demo & dev"), Path::new("/bin/harness"), dir).unwrap();
    assert!(config["service"]
        .as_str()
        .unwrap()
        .contains("HARNESS_ENGINEER=\""));
    assert!(config["plist"]
        .as_str()
        .unwrap()
        .contains(&schedule::scope(dir).unwrap()));
    assert!(config["plist"]
        .as_str()
        .unwrap()
        .contains("/demo &amp; dev"));
    assert!(config["service"]
        .as_str()
        .unwrap()
        .contains("followup tick"));
    assert!(config["timer"]
        .as_str()
        .unwrap()
        .contains("OnUnitInactiveSec=60s"));
}

#[test]
fn merged_receipt_retires_only_ordinary_deliveries() {
    let home = Home::new("followup-merged-");
    let dir = home.dir.path();
    for revision in [1, 2] {
        enqueue(dir, &request(revision)).unwrap();
        run_one(dir, 1, |_| json!({"status":"verified","major":revision==2})).unwrap();
        run_one(dir, 2, |_| json!({"status":"accepted"})).unwrap();
    }
    for _ in 0..2 {
        run_one(dir, 33, |e| {
            assert_eq!(e["action"], "receipt");
            json!({"status":"merged"})
        })
        .unwrap();
    }
    let jobs = load(dir).unwrap();
    assert!(jobs[0].state == State::Merged);
    assert!(jobs[1].state == State::Accepted);
    run_one(dir, 64, |e| {
        assert_eq!(e["revision"], 2);
        json!({"status":"shown"})
    })
    .unwrap();
    assert!(!run_one(dir, 100, |_| unreachable!()).unwrap());
}

#[test]
fn prompt_survives_a_busy_receipt_store_and_restart() {
    let h = Home::new("followup-busy");
    let dir = h.dir.path();
    let lock = util::locked(&dir.join("outbox.json"), Duration::from_secs(1)).unwrap();
    stage(dir, &request(3)).unwrap();
    drain(dir, Duration::ZERO);
    assert!(load(dir).unwrap().is_empty());
    drop(lock);
    drain(dir, Duration::ZERO);
    stage(dir, &request(3)).unwrap();
    drain(dir, Duration::ZERO);
    assert_eq!(load(dir).unwrap().len(), 1);
    assert_eq!(std::fs::read_dir(dir.join("incoming")).unwrap().count(), 0);
}
