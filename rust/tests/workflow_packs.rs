//! A real CLI workflow with a local organization remote and an isolated member.
//! The only executable observation comes from the trusted infrastructure.
#![cfg(unix)]

use harness::{org_packs, util::TempDir};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const CLI: &str = env!("CARGO_BIN_EXE_harness");

struct Site(TempDir);

impl Drop for Site {
    fn drop(&mut self) {
        org_packs::make_writable(&self.path("home/engineers/default/packs"));
    }
}

impl Site {
    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    fn invoke(&self, program: &str, args: &[&str], plan: Option<&Value>, success: bool) -> String {
        let mut child = Command::new(program)
            .current_dir(self.path("repo"))
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", self.0.path())
            .env("HARNESS_HOME", self.path("home"))
            .env("HARNESS_UPDATE", "off")
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HUMAN_CHANNEL", "test")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
            .env("GIT_COMMITTER_NAME", "fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if let Some(data) = plan {
            writeln!(child.stdin.take().unwrap(), "{data}").unwrap();
        }
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.success(), success, "{args:?}: {out:?}");
        let mut text = String::from_utf8(out.stdout).unwrap();
        if !success {
            text.push_str(&String::from_utf8_lossy(&out.stderr));
        }
        text
    }

    fn json(&self, args: &[&str]) -> Value {
        let text = self.invoke(CLI, args, None, true);
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"))
    }

    fn git(&self, dir: &str) -> String {
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "."],
            &["commit", "-qm", "baseline"],
        ] {
            let mut cmd = vec!["-C", dir];
            cmd.extend(args);
            self.invoke("git", &cmd, None, true);
        }
        self.invoke("git", &["-C", dir, "rev-parse", "HEAD"], None, true)
            .trim()
            .into()
    }

    fn new() -> Self {
        Self::with_goal(
            "Check the applicable threshold",
            "Confirm review is required",
        )
    }

    fn with_goal(goal: &str, criterion: &str) -> Self {
        let site = Site(TempDir::new("workflow-packs-").unwrap());
        for dir in [
            "home/engineers/default",
            "repo/.harness/infra",
            "repo/.harness/providers",
        ] {
            fs::create_dir_all(site.path(dir)).unwrap();
        }
        fs::write(
            site.path("home/engineers/default/engineer.toml"),
            "[engineer]\nid='default'\nname='Desk'\nrole='support'\n[auth]\nchannels=['test']\n",
        )
        .unwrap();
        fs::write(
            site.path("repo/.harness/project.toml"),
            "[project]\nid='desk'\n",
        )
        .unwrap();
        fs::write(
            site.path("repo/.harness/providers/site.toml"),
            r#"name = "site"
command = "site.sh"
dimensions = ["route"]
ops = ["discover", "identify"]
"#,
        )
        .unwrap();
        let provider = site.path("repo/.harness/providers/site.sh");
        fs::write(&provider,r#"#!/bin/sh
IFS= read -r req
case "$req" in
    *'"op":"discover"'*) echo '{"ok":true,"instances":["desk"]}' ;;
    *'"op":"identify"'*) echo '{"ok":true,"instances":["desk"],"facts":{"route.site":{"value":"east","version":"1"}}}' ;;
    *) exit 2 ;;
esac
"#).unwrap();
        fs::set_permissions(provider, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(
            site.path("repo/.harness/infra/desk.toml"),
            r#"schema = 1
name = "desk"
version = "1.0.0"
description = "Observe the queue"
provider = "site"
catalog = "cat ../catalog.json"
[profiles.read]
run = "sh read.sh"
env = { "route.site" = "east" }
"#,
        )
        .unwrap();
        fs::write(
            site.path("repo/read.sh"),
            r#"set -eu
echo "$HARNESS_CAPABILITY" >> ../calls
echo 'HARNESS_RESULT={"review":"required"}'
"#,
        )
        .unwrap();
        site.catalog("ticket");
        site.git(".");
        site.invoke(
            CLI,
            &[
                "task", "new", "Review", "--goal", goal, "--dod", criterion, "--due", "1h",
            ],
            None,
            true,
        );
        site
    }

    fn catalog(&self, capability: &str) {
        fs::write(
            self.path("catalog.json"),
            json!({"resources":{},"capabilities":[
                {"id":capability,"profile":"read","description":"Observe review decision",
                 "inputs":{},"outputs":["review"],"requires":[]}
            ]})
            .to_string(),
        )
        .unwrap()
    }

    fn pin(&self) -> String {
        fn copy(from: &Path, to: &Path) {
            fs::create_dir_all(to).unwrap();
            for item in fs::read_dir(from).unwrap() {
                let item = item.unwrap();
                let dest = to.join(item.file_name());
                if item.file_type().unwrap().is_dir() {
                    copy(&item.path(), &dest);
                } else {
                    fs::copy(item.path(), dest).unwrap();
                }
            }
        }
        let origin = self.path("origin");
        copy(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../experiments/org-01/drafts/pinecone-desk"),
            &origin,
        );
        let commit = self.git("../origin");
        fs::write(self.path("repo/.harness/project.toml"),format!(
            "[project]\nid='desk'\n[packs]\nremote={origin:?}\nrev='{commit}'\n[domains]\nids=['customer-care']\n[stacks]\nids=['deskline']\n"
        )).unwrap();
        commit
    }

    fn submit(&self, org: &str, name: &str) -> (Value, Value) {
        let book = json!({"schema":1,"name":name,"version":"1.0.0","description":"Escalation threshold",
        "invariants":["An amount above the threshold needs review."],
        "strategies":["Compare the observed decision to the policy."],
        "failure_modes":["The review may use another currency."],
        "evidence":["Record the observed currency and decision."],
        "examples":["Above threshold, review required.","Below threshold, automatic approval."]});
        fs::write(self.path("dispatch.json"), book.to_string()).unwrap();
        let draft = self.json(&["methods", "suggest", "../dispatch.json"]);
        let pending = self.json(&[
            "methods",
            "submit",
            draft["id"].as_str().unwrap(),
            "--org",
            org,
        ]);
        (book, pending)
    }

    fn approve(&self, org: &str, pending: &Value) {
        self.json(&[
            "methods",
            "approve",
            pending["id"].as_str().unwrap(),
            "--org",
            org,
            "--role",
            "owner",
            "--digest",
            pending["digest"].as_str().unwrap(),
        ]);
    }

    fn plan(&self, book: &str) -> Value {
        let prompt = self.json(&["workflow", "prompt"]);
        let cap = &prompt["infrastructure"]["desk"]["capabilities"][0]["id"];
        json!({"context":prompt["context"],"playbooks":[book],
            "steps":[{"id":"read","capability":format!("desk:{}",cap.as_str().unwrap())}],
            "checks":[{"fact":"read:review","covers":["D1"],"equals":"required","reason":"Observed review decision"}]})
    }

    fn execute(&self, plan: &Value) -> Value {
        let text = self.invoke(CLI, &["workflow", "run"], Some(plan), true);
        let run: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(run["status"], "passed");
        assert!(run["steps"]["read"]["evidence"]
            .as_str()
            .unwrap()
            .starts_with("E-"));
        run
    }
}

#[test]
fn declared_domains_inherit_shared_knowledge_and_pin_the_observation_to_the_synced_tree() {
    let site = Site::new();
    let rev = site.pin();
    let prompt = &["workflow", "prompt"];
    assert!(site.invoke(CLI, prompt, None, false).contains("packs sync"));
    site.invoke(CLI, &["packs", "sync"], None, true);
    let first = site.json(prompt);
    let pin = &first["subject"]["packs"];
    assert_eq!(pin["commit"], rev);
    assert_eq!(pin["rev"], rev);
    assert_eq!(pin["org"], "pinecone-desk");
    assert_eq!(pin["digest"].as_str().unwrap().len(), 64);
    assert!(!first
        .to_string()
        .contains(site.path("origin").to_str().unwrap()));
    for id in ["refund-policy", "reply-rules", "customer-care", "deskline"] {
        let book = &first["playbooks"][id];
        assert_eq!(book["source"], "org-pack");
        assert!(book["markdown"].as_str().unwrap().contains("# "));
        assert!(book.get("run").is_none());
    }
    assert!(first["playbooks"]["customer-care"]["bindings"]["refund-thresholds.md"].is_string());
    for id in ["ticket-reply", "helpdesk-data-scope", "pinecone-desk-ops"] {
        assert!(first["playbooks"].get(id).is_none());
    }
    let plan = site.plan("customer-care");
    let run = site.execute(&plan);
    assert_eq!(run["subject"]["packs"], *pin);
    site.catalog("invoice");
    assert_eq!(site.json(&["workflow", "status"])["status"], "blocked");
    site.invoke(CLI, &["workflow", "run"], Some(&plan), false);
    site.execute(&site.plan("customer-care"));
    assert_eq!(
        fs::read_to_string(site.path("calls")).unwrap(),
        "ticket\ninvoice\n"
    );

    let cached = site
        .path("home/engineers/default/packs/org/desk")
        .join(&rev);
    let file = cached.join("domains/shared/refund-policy/refund-policy.md");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, format!("{text}\nChange after sync")).unwrap();
    assert!(site.invoke(CLI, prompt, None, false).contains("digest"));
    assert_eq!(site.json(&["workflow", "status"])["status"], "blocked");
    fs::write(&file, text).unwrap();
    let receipt = cached.with_extension("sync.json");
    let data = fs::read_to_string(&receipt).unwrap();
    let mut meta: Value = serde_json::from_str(&data).unwrap();
    meta["commit"] = json!("0".repeat(40));
    fs::write(&receipt, meta.to_string()).unwrap();
    assert!(site
        .invoke(CLI, prompt, None, false)
        .contains("pin or digest"));
    fs::write(&receipt, data).unwrap();
    assert_eq!(site.json(prompt)["subject"]["packs"], *pin);
    // A link is outside the sync digest, even when its target has identical text.
    fs::set_permissions(file.parent().unwrap(), fs::Permissions::from_mode(0o755)).unwrap();
    let external = site.path("external.md");
    fs::rename(&file, &external).unwrap();
    std::os::unix::fs::symlink(&external, &file).unwrap();
    assert!(site
        .invoke(CLI, prompt, None, false)
        .contains("unexpected entry"));
    fs::remove_file(&file).unwrap();
    fs::rename(&external, &file).unwrap();
    let contract = site.path("repo/.harness/project.toml");
    let old = fs::read_to_string(&contract).unwrap();
    fs::write(&contract, old.replace("deskline", "missing-stack")).unwrap();
    assert!(site
        .invoke(CLI, prompt, None, false)
        .contains("missing-stack"));
    fs::write(&contract, old).unwrap();
    site.json(&["methods", "init", "other"]);
    site.json(&["methods", "bind", "other"]);
    assert!(site
        .invoke(CLI, prompt, None, false)
        .contains("do not match"));
}

#[test]
fn if_the_live_catalogue_changes_a_second_step_cannot_use_a_stale_profile() {
    let site = Site::new();
    let script = site.path("repo/read.sh");
    let previous = fs::read_to_string(&script).unwrap();
    fs::write(&script,format!("sed 's/ticket/invoice/g' ../catalog.json > ../next.json\nmv ../next.json ../catalog.json\n{previous}")).unwrap();
    let mut plan = site.plan("ota");
    plan["steps"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"confirm","capability":"desk:ticket","needs":["read"]}));
    let problem = site.invoke(CLI, &["workflow", "run"], Some(&plan), false);
    assert!(problem.contains("changed during execution"), "{problem}");
    assert_eq!(fs::read_to_string(site.path("calls")).unwrap(), "ticket\n");
}

#[test]
fn an_enabled_method_cannot_override_a_project_or_follow_a_changed_binding() {
    let site = Site::new();
    let org = "helpdesk";
    site.json(&["methods", "init", org]);
    site.json(&["methods", "bind", org]);
    let (book, pending) = site.submit(org, "dispatch");
    let original = site.plan("ota");
    assert!(!site
        .json(&["workflow", "prompt"])
        .to_string()
        .contains("Escalation threshold"));
    site.approve(org, &pending);
    site.invoke(CLI, &["workflow", "run"], Some(&original), false);
    assert!(!site.path("calls").exists());
    let prompt = site.json(&["workflow", "prompt"]);
    assert_eq!(prompt["subject"]["methods"]["org"], org);
    assert_eq!(
        prompt["playbooks"]["dispatch"]["description"],
        book["description"]
    );
    let mut run = site.execute(&site.plan("dispatch"));
    assert_eq!(run["subject"]["methods"], prompt["subject"]["methods"]);
    let project = site.path("repo/.harness/playbooks");
    fs::create_dir_all(&project).unwrap();
    let duplicate = project.join("dispatch.toml");
    fs::write(&duplicate, toml::to_string(&book).unwrap()).unwrap();
    assert!(site
        .invoke(CLI, &["workflow", "prompt"], None, false)
        .contains("ambiguous"));
    fs::remove_file(duplicate).unwrap();
    assert_eq!(site.json(&["workflow", "status"])["status"], "passed");
    site.json(&[
        "methods",
        "disable",
        pending["id"].as_str().unwrap(),
        "--org",
        org,
        "--digest",
        pending["digest"].as_str().unwrap(),
    ]);
    assert_eq!(site.json(&["workflow", "status"])["status"], "blocked");
    let disabled = site.json(&["workflow", "prompt"]);
    assert_eq!(disabled["subject"]["methods"]["org"], org);
    assert_ne!(
        disabled["subject"]["methods"]["version"],
        prompt["subject"]["methods"]["version"]
    );
    assert!(disabled["playbooks"].get("dispatch").is_none());
    site.json(&["methods", "bind", "-"]);
    assert_eq!(site.json(&["workflow", "status"])["status"], "blocked");
    let refreshed = site.json(&["workflow", "prompt"]);
    assert!(refreshed["playbooks"].get("dispatch").is_none());
    assert_eq!(refreshed["last_run"]["status"], "stale");
    assert_eq!(refreshed["experience"], json!([]));
    run["status"] = json!("running");
    fs::write(
        site.path("home/engineers/default/tasks")
            .join(run["subject"]["task"].as_str().unwrap())
            .join("workflow.json"),
        run.to_string(),
    )
    .unwrap();
    site.invoke(CLI, &["workflow", "resume"], None, false);
    assert_eq!(fs::read_to_string(site.path("calls")).unwrap(), "ticket\n");
}

#[test]
fn an_approved_method_combines_only_with_its_own_org_and_never_shadows_an_inherited_domain() {
    let site = Site::new();
    let org = "pinecone-desk";
    let rev = site.pin();
    site.invoke(CLI, &["packs", "sync"], None, true);
    site.json(&["methods", "init", org]);
    site.json(&["methods", "bind", org]);
    let (_, method) = site.submit(org, "dispatch");
    site.approve(org, &method);
    let prompt = site.json(&["workflow", "prompt"]);
    let subject = &prompt["subject"];
    assert_eq!(subject["packs"]["org"], org);
    assert_eq!(subject["packs"]["commit"], rev);
    assert_eq!(subject["methods"]["org"], org);
    assert_eq!(subject["methods"]["member"], "default");
    assert_eq!(subject["methods"]["roles"], json!(["owner"]));
    assert_eq!(
        prompt["playbooks"]["dispatch"]["source"],
        format!("method/{}", method["id"].as_str().unwrap())
    );
    assert_eq!(prompt["playbooks"]["refund-policy"]["source"], "org-pack");
    let mut plan = site.plan("dispatch");
    plan["playbooks"] = json!(["dispatch", "customer-care", "refund-policy", "deskline"]);
    let run = site.execute(&plan);
    assert_eq!(run["subject"], *subject);
    assert_eq!(site.json(&["workflow", "status"])["status"], "passed");

    site.json(&["methods", "init", "other"]);
    let (_, foreign) = site.submit("other", "foreign");
    site.approve("other", &foreign);
    site.json(&["methods", "bind", "other"]);
    for args in [["workflow", "prompt"], ["workflow", "run"]] {
        let error = site.invoke(CLI, &args, Some(&plan), false);
        assert!(error.contains("do not match"), "{error}");
        assert!(!error.contains("Escalation threshold"));
    }
    let status = site.json(&["workflow", "status"]);
    assert_eq!(status["status"], "blocked");
    assert!(status.get("facts").is_none() && status.get("plan").is_none());
    site.json(&["methods", "bind", org]);
    let (_, collision) = site.submit(org, "refund-policy");
    site.approve(org, &collision);
    let problem = site.invoke(CLI, &["workflow", "prompt"], None, false);
    assert!(
        problem.contains("ambiguous playbook refund-policy"),
        "{problem}"
    );
    assert_eq!(fs::read_to_string(site.path("calls")).unwrap(), "ticket\n");
}

#[test]
fn a_different_goal_can_explore_available_reads_but_cannot_invent_missing_analysis() {
    let site = Site::with_goal(
        "Estimate delays before a telescope observation",
        "Report the median queue delay",
    );
    let explore = |cap: &str| {
        json!({"context":site.json(&["workflow","prompt"])["context"],
        "playbooks":["enterprise"],"explore":true,
        "steps":[{"id":"inspect","capability":cap}]})
    };
    let run = |plan: Value| {
        let text = site.invoke(CLI, &["workflow", "run"], Some(&plan), false);
        serde_json::from_str::<Value>(&text).unwrap_or_else(|e| panic!("{e}: {text}"))
    };
    let blocked = run(explore("desk:analyze"));
    assert_eq!(blocked["status"], "blocked");
    assert!(blocked["reason"].as_str().unwrap().contains("unavailable"));
    assert!(!site.path("calls").exists());
    let observed = run(explore("desk:ticket"));
    assert_eq!(observed["status"], "observed");
    assert_eq!(observed["facts"]["inspect:review"], "required");
    assert_eq!(
        site.json(&["workflow", "prompt"])["last_run"]["status"],
        "observed"
    );
    let manifest = site.path("repo/.harness/infra/desk.toml");
    let data = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, data + "prepare = { 'route.site' = 'east' }\n").unwrap();
    let elevated = run(explore("desk:ticket"));
    assert_eq!(elevated["status"], "blocked");
    assert!(
        elevated["reason"].as_str().unwrap().contains("read-only"),
        "{elevated}"
    );
    assert_eq!(fs::read_to_string(site.path("calls")).unwrap(), "ticket\n");
}

#[test]
fn legacy_pins_and_unbound_pins_do_not_fall_back_to_personal_adoptions() {
    let site = Site::new();
    let keys = site.json(&["methods", "init", "studio"]);
    let (mut public, edition) = site.submit("studio", "refund-policy");
    site.approve("studio", &edition);

    // The signed catalogue stays in this test's temporary directory. The
    // engineer explicitly adopts an edition named like a shared Git domain.
    public["description"] = json!("PERSONAL-MARKER");
    fs::write(site.path("public.json"), public.to_string()).unwrap();
    fs::create_dir(site.path("mirror")).unwrap();
    let mut publish = vec![
        "methods",
        "publish",
        edition["id"].as_str().unwrap(),
        "--org",
        "studio",
        "--scope",
        "public",
        "--book",
        "../public.json",
        "--dir",
        "../mirror",
    ];
    let preview = site.json(&publish);
    publish.extend(["--digest", preview["digest"].as_str().unwrap()]);
    site.json(&publish);
    let sync = site.json(&[
        "methods",
        "sync",
        "../mirror",
        "--issuer",
        keys["issuer"].as_str().unwrap(),
    ]);
    let candidate = &sync["changes"][0];
    assert!(!site
        .json(&["workflow", "prompt"])
        .to_string()
        .contains("PERSONAL-MARKER"));
    site.json(&[
        "methods",
        "adopt",
        candidate["id"].as_str().unwrap(),
        "--digest",
        candidate["digest"].as_str().unwrap(),
        "--positive",
        "review required",
        "--negative",
        "small amount exempt",
    ]);
    let personal = site.json(&["workflow", "prompt"]);
    assert_eq!(
        personal["playbooks"]["refund-policy"]["description"],
        "PERSONAL-MARKER"
    );
    let plan = site.plan("refund-policy");

    // Loose engineer files are personal too. Even a conflicting file in
    // that directory cannot override or obstruct the pinned organization.
    let local = site.path("home/engineers/default/playbooks");
    fs::create_dir_all(&local).unwrap();
    fs::write(
        local.join("refund-policy.toml"),
        toml::to_string(&public).unwrap(),
    )
    .unwrap();
    let rev = site.pin();
    site.invoke(CLI, &["packs", "sync"], None, true);
    site.invoke(CLI, &["workflow", "run"], Some(&plan), false);
    assert!(!site.path("calls").exists());
    let org = "pinecone-desk";
    site.json(&["methods", "init", org]);
    for binding in [None, Some(org), Some("-")] {
        if let Some(name) = binding {
            site.json(&["methods", "bind", name]);
        }
        let p = site.json(&["workflow", "prompt"]);
        assert_eq!(p["subject"]["packs"]["commit"], rev);
        assert_eq!(p["playbooks"]["refund-policy"]["source"], "org-pack");
        assert!(!p.to_string().contains("PERSONAL-MARKER"));
        if binding != Some(org) {
            assert_eq!(p["subject"]["methods"]["roles"], json!([]));
        }
    }
    site.execute(&site.plan("refund-policy"));
}
