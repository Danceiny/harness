use super::*;
use crate::testutil::{self, Home};
fn observation() -> Fact {
    Fact {
        subject: "git:example/acme/front".into(),
        object: "git:example/acme/back".into(),
        kind: "api".into(),
        component: "orders".into(),
        resource: "cancelFee".into(),
        confidence: "observed".into(),
        environment: "production".into(),
        version: "2".into(),
        evidence: "private source:1".into(),
        task: "task-private".into(),
        owner: "agent".into(),
        ..Fact::default()
    }
}
#[test]
fn scoped_correction_and_projection_keep_sources_private() {
    let home = Home::new("relation-version");
    let dir = home.engineer();
    let published = Fact {
        visibility: "shared".into(),
        ..observation()
    };
    let saved = edit(&dir, |s| {
        let (first, new) = s.add(published.clone())?;
        assert!(new);
        assert!(!s.add(published.clone())?.1);
        let (second, new) = s.add(Fact {
            detail: "orders only".into(),
            ..published.clone()
        })?;
        assert!(new);
        assert_ne!(first.id, second.id);
        s.add(Fact {
            version: "3".into(),
            ..observation()
        })?;
        s.add(Fact {
            environment: "test".into(),
            ..observation()
        })?;
        Ok(second)
    })
    .unwrap();
    let s = load(&dir).unwrap();
    assert_eq!(s.facts[0].status, "superseded");
    assert_eq!(visible(&dir, &s).unwrap().len(), 3);
    let summary = shared(&dir).unwrap();
    assert_eq!(summary.len(), 1);
    assert_eq!(summary[0].id, saved.id);
    assert!(summary[0].evidence.is_empty() && summary[0].task.is_empty());
    assert!(withdraw(&dir, &saved.object, &saved.id).is_err());
    withdraw(&dir, &saved.subject, &saved.id).unwrap();
    assert!(shared(&dir).unwrap().is_empty());
    assert_eq!(visible(&dir, &load(&dir).unwrap()).unwrap().len(), 2);
}
#[test]
fn risk_follows_changed_contract_and_not_merely_shared_history() {
    let h = Home::new("relation-impact");
    let root = h.dir.path().join("back");
    testutil::repository(&root);
    testutil::git(
        &root,
        &[
            "git",
            "remote",
            "add",
            "origin",
            "https://example/acme/back.git",
        ],
    );
    let schema = root.join("api.proto");
    std::fs::write(&schema, "message Order {\n  int32 cancelFee = 1;\n}\n").unwrap();
    testutil::git(&root, &["git", "add", "api.proto"]);
    testutil::git(
        &root,
        &[
            "git",
            "-c",
            "user.name=Test",
            "-c",
            "user.email=t@example.test",
            "commit",
            "-qm",
            "schema",
        ],
    );
    let p = Project::new(root);
    let task = Task {
        id: "T-impact".into(),
        base: util::git_head(&p.root),
        root: p.root.display().to_string(),
        ..Task::default()
    };
    edit(&h.engineer(), |s| {
        s.add(Fact {
            kind: "history".into(),
            ..observation()
        })
    })
    .unwrap();
    std::fs::write(&schema, "message Order {\n}\n").unwrap();
    assert!(impact::problems(&p, &task).unwrap().is_empty());
    let (f, _) = edit(&h.engineer(), |s| s.add(observation())).unwrap();
    let gaps = impact::problems(&p, &task).unwrap();
    assert!(gaps.iter().any(|line| line.contains(&f.id)), "{gaps:?}");
    let trace = impact::trace(&p, Some(&task), "cancelFee", "2", "production").unwrap();
    assert_eq!(trace["steps"][0]["relation"], f.id);
    assert!(impact::assess(&p,&task,&json!({"id":f.id,"outcome":"clear","version":"2","environment":"production","evidence":"no proof"})).is_err());
    assert!(impact::assess(
        &p,
        &task,
        &json!({"id":f.id,"outcome":"runtime","version":"3","environment":"production"})
    )
    .is_err());
    std::fs::write(&schema, "message Order {\n  int32 cancelFee = 1;\n}\n").unwrap();
    assert!(impact::problems(&p, &task).unwrap().is_empty());
}
