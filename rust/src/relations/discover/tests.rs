use super::*;
use crate::testutil::{self, Home};

fn git(root: &Path, args: &[&str]) {
    let (code, _, err) = util::git(root, args);
    assert_eq!(code, 0, "{err}");
}

fn project(home: &Home, name: &str, url: &str) -> Project {
    let root = home.dir.path().join(name);
    testutil::repository(&root);
    if !url.is_empty() {
        git(&root, &["remote", "add", "origin", url]);
    }
    Project::new(util::realpath(&root))
}

fn write(path: &Path, s: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, s).unwrap();
}

#[test]
fn origins_keep_the_host_and_namespace_but_never_the_login_or_query() {
    let expected = Some("git:forge.example/acme/tools/sdk".to_owned());
    for url in [
        "git@forge.example:acme/tools/sdk.git",
        "https://person:private@FORGE.example/acme/tools/sdk?token=hidden",
        "ssh://git@forge.example:22/acme/tools/sdk.git#main",
    ] {
        assert_eq!(remote(url), expected);
    }
    assert_ne!(remote("https://other.example/acme/tools/sdk.git"), expected);
    assert_ne!(
        remote("https://forge.example/another/tools/sdk.git"),
        expected
    );
    assert_eq!(
        remote("https://github.com/ACME/Sdk.git").unwrap(),
        "git:github.com/acme/sdk"
    );
    assert_eq!(
        remote("ssh://git@code.example:2222/org/sdk.git").unwrap(),
        "git:code.example:2222/org/sdk"
    );
    for path in [
        "/tmp/a/b",
        "file:///private/repo",
        "https://host/a/../b",
        "ssh://git@/a/b",
    ] {
        assert_eq!(remote(path), None);
    }
}

mod checkout_tests {
    use super::*;
    #[test]
    fn one_identity_across_worktrees_and_clones_but_not_namesakes() {
        let home = Home::new("relations-origins-");
        let a = project(&home, "one", "git@host.example:acme/orders.git");
        let b = project(&home, "two", "https://host.example/acme/orders");
        let c = project(&home, "three", "https://elsewhere.example/acme/orders");
        for p in [&a, &b, &c] {
            crate::projects::register("orders", "Orders", &p.root).unwrap();
        }
        assert_eq!(known().len(), 2);
        assert_eq!(identity(&a), identity(&b));
        assert_ne!(identity(&a), identity(&c));
        let child = home.dir.path().join("linked");
        git(
            &a.root,
            &[
                "worktree",
                "add",
                "--detach",
                child.to_str().unwrap(),
                "HEAD",
            ],
        );
        assert_eq!(identity(&Project::new(&child)), identity(&a));
        assert_ne!(paths::checkout(&a.root), paths::checkout(&child));
        let local = project(&home, "offline", "");
        assert!(identity(&local).starts_with("local:"));
    }
}

#[test]
fn packages_paths_and_promoted_components_keep_their_real_owners() {
    let home = Home::new("relations-cargo-");
    let app = project(&home, "app", "https://forge.example/acme/app");
    let resource = app.root.join("services/order");
    write(
        &app.root.join("Cargo.toml"),
        r#"[workspace]
members = ["services/*"]
[dependencies]
order = { path = "services/order" }
store = { git = "https://token@forge.example/internal/tools/store.git?secret" }
"#,
    );
    write(
        &resource.join("Cargo.toml"),
        "[package]\nname = 'order'\n[dependencies]\nserde='1'\n",
    );
    let before = scan(&app, None).unwrap();
    assert!(before
        .iter()
        .any(|f| f.kind == "owns" && f.target_component == "services/order"));
    assert!(before.iter().any(|f| f.kind == "depends"
        && f.target_component == "services/order"
        && f.object == identity(&app)));
    assert!(before
        .iter()
        .any(|f| f.component == "services/order" && f.object == "pkg:cargo/serde"));
    assert!(before
        .iter()
        .any(|f| f.object == "git:forge.example/internal/tools/store"));
    assert!(!format!("{before:?}").contains("secret"));
    write(
        &resource.join(".harness/project.toml"),
        "[project]\nid='order'\n",
    );
    let after = scan(&app, None).unwrap();
    assert!(after
        .iter()
        .any(|f| f.kind == "depends" && f.object == "git:forge.example/acme/app#services/order"));
    assert!(!after
        .iter()
        .any(|f| f.kind == "owns" || f.object == "pkg:cargo/serde"));
}

#[test]
fn a_package_name_shared_by_two_projects_never_selects_the_first() {
    let home = Home::new("relations-npm-");
    let app = project(&home, "app", "https://forge.example/acme/app");
    let one = project(&home, "one", "https://forge.example/acme/one");
    let two = project(&home, "two", "https://forge.example/acme/two");
    for owner in [&one, &two] {
        write(&owner.root.join("package.json"), r#"{"name":"@acme/lib"}"#);
        crate::projects::register("lib", "lib", &owner.root).unwrap();
    }
    write(
        &app.root.join("package.json"),
        r#"{"dependencies":{"@acme/lib":"^1","first":"file:../one","tool":"github:org/tool#feature"}}"#,
    );
    let facts = scan(&app, None).unwrap();
    assert!(facts
        .iter()
        .any(|f| f.object == "pkg:npm/@acme/lib" && f.confidence == "inferred"));
    assert!(facts
        .iter()
        .any(|f| f.object == "git:forge.example/acme/one" && f.confidence == "observed"));
    assert!(facts.iter().any(|f| f.object == "git:github.com/org/tool"));
}

#[test]
fn unregistered_modules_leave_references_without_fetching_code() {
    let home = Home::new("relations-go-");
    let app = project(&home, "app", "https://forge.example/acme/app");
    write(&app.root.join("go.mod"),"module example.com/app\nrequire (\n github.com/Acme/Tools/v2 v2.0.0\n internal.dev/api v1.0.0\n)\n");
    write(&app.root.join(".gitmodules"),"[submodule \"shared\"]\n path = vendor/shared\n url = git@forge.example:acme/lib/shared.git\n");
    let facts = scan(&app, None).unwrap();
    assert!(facts.iter().any(|f| f.object == "git:github.com/acme/tools"
        && f.resource == "pkg:go/github.com/Acme/Tools/v2"));
    assert!(facts.iter().any(|f| f.object == "pkg:go/internal.dev/api"));
    assert!(facts
        .iter()
        .any(|f| f.object == "git:forge.example/acme/lib/shared"));
}

#[test]
fn initialization_reads_only_task_links_while_task_scans_find_changed_contracts_and_references() {
    let home = Home::new("relations-task-");
    let app = project(&home, "app", "https://forge.example/acme/app");
    let lib = project(&home, "core", "https://forge.example/acme/core");
    crate::projects::register("core", "core", &lib.root).unwrap();
    let task = Task {
        id: "T-order".into(),
        root: app.root.to_string_lossy().into_owned(),
        related: vec!["T-core".into()],
        ..Task::default()
    };
    let other = Task {
        id: "T-core".into(),
        root: lib.root.to_string_lossy().into_owned(),
        related: vec![task.id.clone()],
        ..Task::default()
    };
    fs::create_dir_all(paths::tasks_dir()).unwrap();
    for item in [&task, &other] {
        crate::tasks::index_in(&paths::tasks_dir(), item);
    }
    write(
        &crate::handoff::path_for(&task),
        &format!("{}\nhttps://github.com/acme/generated\n{}\nPrivate conversation https://github.com/acme/catalog/issues/23?token=something",
            crate::handoff::META_BEGIN, crate::handoff::META_END),
    );
    write(
        &app.root.join("api/order.ts"),
        "interface Order {\n cancelFee: number;\n}\n",
    );
    git(&app.root, &["add", "."]);
    git(
        &app.root,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-m",
            "contract",
        ],
    );
    write(
        &app.root.join("api/order.ts"),
        "interface Order {\n rate: string;\n}\n",
    );
    let fields = changed_contracts(&app, &task);
    assert!(
        fields.contains(&("api/order.ts".into(), "cancelFee".into())),
        "{fields:?}"
    );
    let initial = scan(&app, None).unwrap();
    assert!(
        initial
            .iter()
            .any(|f| f.kind == "history" && f.object == identity(&lib)),
        "{initial:?}"
    );
    assert_eq!(initial.iter().filter(|f| f.kind == "history").count(), 1);
    assert!(!initial.iter().any(|f| f.object.contains("catalog")));
    let after = scan(&app, Some(&task)).unwrap();
    assert!(
        after
            .iter()
            .any(|f| f.object == "git:github.com/acme/catalog"),
        "{after:?}"
    );
    assert!(!after.iter().any(|f| f.object.contains("generated")));
    assert!(!format!("{after:?}").contains("Private conversation"));
    assert!(!format!("{after:?}").contains("something"));
}

#[test]
fn changed_contracts_find_json_tags_routes_and_protocol_fields() {
    for (line, name) in [
        ("Fee int64 `json:\"cancelFee,omitempty\"`", "cancelFee"),
        ("  required string cancel_fee = 3;", "cancel_fee"),
        ("  \"chargeAmount\": 12,", "chargeAmount"),
        ("/orders/{id}:", "/orders/{id}"),
    ] {
        assert!(changes::fields(line).any(|key| key == name), "{line}");
    }
}

#[test]
fn init_and_checkpoints_query_git_only_for_matched_projects() {
    let mut home = Home::new("relations-git-calls-");
    let app = project(&home, "app", "https://forge.example/acme/ui");
    let sdk = project(&home, "sdk", "https://forge.example/acme/sdk");
    let unrelated = project(&home, "unrelated", "https://forge.example/elsewhere/other");
    for (name, p) in [("sdk", &sdk), ("other", &unrelated)] {
        crate::projects::register(name, name, &p.root).unwrap();
        write(
            &p.root.join("package.json"),
            &format!(r#"{{"name":"{name}"}}"#),
        );
    }
    write(
        &app.root.join("package.json"),
        r#"{"dependencies":{"sdk":"1.0"}}"#,
    );
    let task = Task {
        id: "T-app".into(),
        root: app.root.to_string_lossy().into_owned(),
        ..Task::default()
    };
    // Even a real link in the task index is irrelevant if neither end is this project.
    let other = Task {
        id: "T-unrelated".into(),
        root: unrelated.root.to_string_lossy().into_owned(),
        related: vec!["T-sdk".into()],
        ..Task::default()
    };
    let dependency = Task {
        id: "T-sdk".into(),
        root: sdk.root.to_string_lossy().into_owned(),
        ..Task::default()
    };
    fs::create_dir_all(paths::tasks_dir()).unwrap();
    for item in [&task, &other, &dependency] {
        crate::tasks::index_in(&paths::tasks_dir(), item);
    }
    let log = testutil::counting_git(&mut home);
    for t in [None, Some(&task)] {
        let facts = scan(&app, t).unwrap();
        assert!(facts
            .iter()
            .any(|f| f.object == "git:forge.example/acme/sdk" && f.confidence == "inferred"));
        assert!(!facts.iter().any(|f| f.kind == "history"));
    }
    assert!(!testutil::git_calls(&log, &app.root).is_empty());
    assert!(testutil::git_calls(&log, &unrelated.root).is_empty());
}
