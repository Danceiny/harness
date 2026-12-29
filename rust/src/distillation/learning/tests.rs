use super::*;

const SCOPE: &str = "pilot.batch.v1";
const TASK: &str = "t1";
const ITEMS: [&str; 2] = ["private-item-A", "private-item-B"];

fn evidence(items: &[&str], until: i64) -> Coverage {
    Coverage {
        expected: ITEMS.map(str::to_string).to_vec(),
        observed: items.iter().map(|item| item.to_string()).collect(),
        gap_irrelevant: false,
        valid_until: until,
    }
}

fn prepare(lib: &mut Library, task: &str, until: i64) -> Candidate {
    let question = format!("question-{task}");
    let source = format!("source-{task}");
    lib.question(SCOPE, task, &question, &question).unwrap();
    lib.evidence(SCOPE, task, &source, &source, evidence(&ITEMS, until), 1)
        .unwrap();
    lib.candidate(SCOPE, task, 2).unwrap()
}

// Simulate the verifier accepting a particular candidate. The replay tests
// separately check which candidates the actual verifier will accept.
fn activate(lib: &mut Library, task: &str, until: i64) -> String {
    let version = prepare(lib, task, until).version;
    lib.publish(
        SCOPE,
        task,
        &version,
        &format!("evaluation-{task}"),
        &[format!("positive-{task}"), format!("negative-{task}")],
        2,
    )
    .unwrap();
    version
}

#[test]
fn a07_repeated_challenges_do_not_establish_a_fact_and_counterevidence_suspends_it() {
    let mut lib = Library::default();
    for id in ["q1", "q2", "q3", "q3"] {
        lib.question(SCOPE, TASK, "origin", id).unwrap();
    }
    // Even a structured paraphrase of the same source cannot corroborate it.
    lib.evidence(SCOPE, TASK, "origin", "summary", evidence(&ITEMS, 10), 1)
        .unwrap();
    assert_eq!(
        lib.memory(SCOPE, TASK, 1),
        json!({"questions": 3, "status": "pending", "version": null})
    );
    assert!(lib.candidate(SCOPE, TASK, 1).is_none());
    lib.evidence(SCOPE, TASK, "proof", "e1", evidence(&ITEMS[1..], 10), 1)
        .unwrap();
    let draft = lib.candidate(SCOPE, TASK, 1).unwrap();
    lib.publish(SCOPE, TASK, &draft.version, "round", &["case".into()], 1)
        .unwrap();
    assert!(lib.active(SCOPE, 1).is_some());
    lib.evidence(SCOPE, TASK, "counter", "e2", evidence(&ITEMS[..1], 10), 2)
        .unwrap();
    assert_eq!(lib.memory(SCOPE, TASK, 2)["status"], "conflict");
    assert!(lib.recall(SCOPE, false, true, false, 2).is_none());
    assert!(lib.candidate(SCOPE, TASK, 2).is_none());
}

#[test]
fn a08_complete_evidence_replaces_partial_coverage_only_in_the_original_decision() {
    let mut lib = Library::default();
    lib.question(SCOPE, TASK, "q", "q1").unwrap();
    lib.evidence(SCOPE, TASK, "receipt", "e1", evidence(&ITEMS[1..], 10), 1)
        .unwrap();
    let first = lib.memory(SCOPE, TASK, 1);
    assert_eq!(first["status"], "incomplete");
    lib.evidence(SCOPE, TASK, "ledger", "e2", evidence(&ITEMS, 10), 2)
        .unwrap();
    let current = lib.memory(SCOPE, TASK, 2);
    assert_eq!(current["status"], "complete");
    assert_ne!(first["version"], current["version"]);
    assert_eq!(first, lib.memory(SCOPE, TASK, 1));
    assert_eq!(lib.memory(SCOPE, "other", 2)["status"], "unknown");
    assert_eq!(lib.memory("other", TASK, 2)["status"], "unknown");
    assert_eq!(lib.memory(SCOPE, TASK, 10)["status"], "pending");
    let draft = lib.candidate(SCOPE, TASK, 2).unwrap();
    assert_eq!(draft.roots, ["ledger", "q"]);
    assert!(lib.recall(SCOPE, false, true, false, 2).is_none());
    lib.publish(SCOPE, TASK, &draft.version, "round", &["case".into()], 2)
        .unwrap();
    for (complete, can_check, action) in [
        (true, false, "proceed"),
        (false, true, "check"),
        (false, false, "ask"),
    ] {
        assert_eq!(
            lib.recall(SCOPE, complete, can_check, false, 2).unwrap(),
            json!({"version":draft.version,"action":action})
        );
    }
    assert!(lib.recall("other", false, false, false, 2).is_none());
    assert!(lib.recall(SCOPE, false, false, false, 10).is_none());
    assert!(!serde_json::to_string(&lib)
        .unwrap()
        .contains("private-item"));
}

#[test]
fn a10_extra_actions_changed_inputs_and_post_evaluation_substitution_are_rejected() {
    let mut lib = Library::default();
    let draft = prepare(&mut lib, TASK, 10);
    let mut invalid = serde_json::to_value(&draft).unwrap();
    invalid["mandatory_block"] = json!(true);
    assert!(serde_json::from_value::<Candidate>(invalid).is_err());
    lib.question(SCOPE, TASK, "other-question", "q2").unwrap();
    assert!(lib
        .publish(SCOPE, TASK, &draft.version, "verdict", &["fresh".into()], 2)
        .is_err());
    let new = lib.candidate(SCOPE, TASK, 2).unwrap();
    assert!(lib
        .publish(
            SCOPE,
            TASK,
            &new.version,
            "verdict",
            &["source-t1".into()],
            2
        )
        .is_err());
    lib.publish(
        SCOPE,
        TASK,
        &new.version,
        "new-verdict",
        &["fresh".into()],
        2,
    )
    .unwrap();
    lib.releases
        .get_mut(&new.version)
        .unwrap()
        .candidate
        .valid_until += 1;
    assert!(lib.active(SCOPE, 2).is_none());
}

#[test]
fn a11_withdrawal_blocks_stale_publication_redelivery_and_old_backup_recall() {
    let mut lib = Library::default();
    let first = activate(&mut lib, TASK, 100);
    let waiting = lib.candidate(SCOPE, TASK, 2).unwrap();
    let backup = serde_json::to_vec(&lib).unwrap();
    let mut restored = serde_json::from_slice::<Library>(&backup).unwrap();
    for store in [&mut lib, &mut restored] {
        assert_eq!(store.revoke("question-t1"), 1);
        assert_eq!(store.revoke("question-t1"), 0);
        assert!(store.active(SCOPE, 3).is_none());
        assert!(store.rollback(SCOPE, &first, 3).is_err());
        assert!(store
            .question(SCOPE, TASK, "question-t1", "rephrasing")
            .is_err());
        assert!(store
            .evidence(
                SCOPE,
                TASK,
                "question-t1",
                "summary",
                evidence(&ITEMS, 10),
                3
            )
            .is_err());
        assert!(store
            .publish(
                SCOPE,
                TASK,
                &waiting.version,
                "late",
                &["late-case".into()],
                3
            )
            .is_err());
        assert_eq!(store.memory(SCOPE, TASK, 3)["status"], "complete");
    }
}

#[test]
fn a12_rebuild_depends_only_on_independent_sources_and_new_cases() {
    let mut lib = Library::default();
    let old = activate(&mut lib, TASK, 10);
    assert_eq!(lib.revoke("source-t1"), 1);
    assert!(lib.candidate(SCOPE, TASK, 3).is_none());
    assert!(lib
        .evidence(SCOPE, TASK, "source-t1", "summary", evidence(&ITEMS, 20), 3)
        .is_err());
    lib.evidence(
        SCOPE,
        TASK,
        "independent",
        "spec",
        evidence(&ITEMS[1..], 20),
        3,
    )
    .unwrap();
    let new = lib.candidate(SCOPE, TASK, 3).unwrap();
    assert_ne!(new.version, old);
    assert_eq!(new.roots, ["independent", "question-t1"]);
    assert_eq!(lib.memory(SCOPE, TASK, 3)["status"], "incomplete");
    assert!(lib
        .publish(
            SCOPE,
            TASK,
            &new.version,
            "eval2",
            &["positive-t1".into()],
            3
        )
        .is_err());
    lib.publish(
        SCOPE,
        TASK,
        &new.version,
        "eval2",
        &["fresh1".into(), "fresh2".into()],
        3,
    )
    .unwrap();
    assert_eq!(lib.active(SCOPE, 3).unwrap().version, new.version);
    assert_eq!(lib.revoke("fresh2"), 1);
    assert!(lib.recall(SCOPE, false, true, false, 3).is_none());
}

#[test]
fn a14_major_miss_with_an_expired_fallback_disables_recall_and_keeps_the_reason() {
    let mut lib = Library::default();
    activate(&mut lib, TASK, 5);
    let version = activate(&mut lib, "t2", 10);
    let feedback = Feedback {
        adopted: true,
        checked: true,
        corrected: true,
        major_miss: true,
        latency_ms: 5,
        outcome_root: "miss".into(),
    };
    for _ in 0..2 {
        lib.feedback(SCOPE, "real", &version, feedback.clone(), 5)
            .unwrap();
    }
    assert!(lib.recall(SCOPE, false, true, false, 5).is_none());
    assert_eq!(lib.uses.len(), 1);
    assert!(matches!(
        lib.releases[&version].retired,
        Some(Retirement::MajorMiss)
    ));
}

#[test]
fn rollback_restores_a_valid_predecessor_without_allowing_an_old_publish_job_to_resume() {
    let mut lib = Library::default();
    let first = activate(&mut lib, TASK, 10);
    let waiting = prepare(&mut lib, "waiting", 10);
    let second = activate(&mut lib, "t2", 10);
    assert_eq!(
        lib.rollback(SCOPE, &second, 3).unwrap(),
        Some(first.clone())
    );
    assert_eq!(lib.active(SCOPE, 3).unwrap().version, first);
    assert!(lib
        .publish(
            SCOPE,
            "waiting",
            &waiting.version,
            "stale",
            &["holdout".into()],
            3
        )
        .is_err());
    lib.question("other", "late", "positive-t1", "late-q")
        .unwrap();
    assert!(lib.active(SCOPE, 3).is_none());
}

#[test]
fn malformed_expired_or_changed_evidence_never_changes_the_existing_record() {
    let mut lib = Library::default();
    let original = prepare(&mut lib, TASK, 10);
    for invalid in [
        evidence(&["extra"], 10),
        evidence(&[""], 10),
        evidence(&[ITEMS[0], ITEMS[0]], 10),
        evidence(&ITEMS, 1),
    ] {
        assert!(lib.evidence(SCOPE, TASK, "new", "e", invalid, 2).is_err());
    }
    assert!(lib
        .evidence(
            SCOPE,
            TASK,
            "source-t1",
            "source-t1",
            evidence(&ITEMS[1..], 10),
            2
        )
        .is_err());
    lib.evidence(
        SCOPE,
        TASK,
        "source-t1",
        "source-t1",
        evidence(&ITEMS, 10),
        2,
    )
    .unwrap();
    assert_eq!(
        lib.candidate(SCOPE, TASK, 2).unwrap().version,
        original.version
    );
}
