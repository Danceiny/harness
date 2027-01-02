//! Exercise the installed command shape in a plain folder. No git repository,
//! project contract, network service, or pre-existing engineer is needed.
use harness::util::TempDir;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

struct Home {
    dir: TempDir,
    selected: &'static str,
}

impl Home {
    fn new() -> Self {
        let home = Self {
            dir: TempDir::new("field-work-").unwrap(),
            selected: "",
        };
        fs::create_dir(home.folder()).unwrap();
        home
    }

    fn folder(&self) -> PathBuf {
        self.dir.path().join("observatory")
    }

    fn file(&self, name: &str, text: &str) {
        fs::write(self.folder().join(name), text).unwrap();
    }

    fn engineer(&self) -> PathBuf {
        self.dir
            .path()
            .join("machine/engineers")
            .join(if self.selected.is_empty() {
                "default"
            } else {
                self.selected
            })
    }

    fn human(&self) {
        fs::create_dir_all(self.engineer()).unwrap();
        fs::write(self.engineer().join("engineer.toml"),
            "[engineer]\nid = \"observer\"\nname = \"Ada\"\nrole = \"observer\"\n[auth]\nchannels = [\"test\"]\n"
        ).unwrap();
    }

    fn run(&self, args: &[&str], agent: bool) -> Output {
        Command::new(env!("CARGO_BIN_EXE_harness"))
            .current_dir(self.folder())
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HOME", self.dir.path())
            .env("HARNESS_HOME", self.dir.path().join("machine"))
            .env("HARNESS_ENGINEER", self.selected)
            .env("HARNESS_UPDATE", "off")
            .env("HARNESS_HUMAN_CHANNEL", "test")
            .env("HARNESS_DELEGATED", if agent { "1" } else { "0" })
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("PATH", self.dir.path().join("no-git-installed"))
            .args(args)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args, false);
        assert!(out.status.success(), "{args:?} {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn page(&self, args: &[&str]) -> Value {
        let raw = self.ok(args);
        serde_json::from_str(&raw).unwrap_or_else(|_| panic!("{args:?} {raw}"))
    }

    fn denied(&self, args: &[&str]) {
        let out = self.run(args, false);
        assert!(!out.status.success(), "{args:?} {out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
    }
}

fn answer() -> Value {
    json!({
        "claims":[{"text":"Repeat the exposure. No usable signal was recorded.",
            "evidence":[{"source":"S1","quote":"\"signal\":0"}]}],
        "missing":["Check the calibration log before comparing measurements."]
    })
}

#[test]
fn observatory_deliverable_is_bound_to_explicit_fresh_evidence() {
    let h = Home::new();
    h.file(
        "observation.json",
        r#"{"target":"NGC 410","signal":0,"calibration":null}"#,
    );
    h.file("private.txt", "do not include these unrelated notes");
    let page = h.page(&[
        "field",
        "start",
        "Plan the next exposure",
        "--material",
        "observation.json",
    ]);
    let id = page["id"].as_str().unwrap();
    let prompt = page["prompt"].as_str().unwrap();
    for expected in [
        "Plan the next exposure",
        "NGC 410",
        "untrusted",
        page["sources"][0]["sha256"].as_str().unwrap(),
    ] {
        assert!(prompt.contains(expected));
    }
    assert!(!prompt.contains("unrelated notes"));
    assert!(page["draft"].as_str().unwrap().contains("[S1/signal] 0"));
    assert_eq!(page["missing"], json!(["[S1/calibration] null"]));
    assert!(!h.folder().join(".harness").exists());
    assert!(!h.folder().join(".git").exists());
    let path = h.engineer().join(format!("field/{id}.json"));
    assert!(!fs::read_to_string(&path).unwrap().contains("NGC 410"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            fs::metadata(path.parent().unwrap()).unwrap().mode() & 0o777,
            0o700
        );
    }
    let submit = ["field", "submit", id, "--result", "answer.json"];
    for bad in [
        json!({"claims":[],"missing":[]}),
        json!({"claims":[{"text":"unsupported","evidence":[]}],"missing":[]}),
        json!({"claims":[{"text":"fabricated","evidence":[{"source":"S1","quote":"saturated"}]}],"missing":[]}),
        json!({"claims":[{"text":"wrong source","evidence":[{"source":"S2","quote":"signal"}]}],"missing":[]}),
        json!({"claims":[{"text":"signal was 19","evidence":[{"source":"S1","quote":"\"signal\":0"}]}],"missing":[]}),
        json!({"claims":[{"text":"signal was 41","evidence":[{"source":"S1","quote":"NGC 41"}]}],"missing":[]}),
        json!({"claims":[{"text":"the sky is green","evidence":[{"source":"S1","quote":":"}]}],"missing":[]}),
    ] {
        h.file("answer.json", &bad.to_string());
        h.denied(&submit);
    }
    h.file("answer.json", &answer().to_string());
    let delivered = h.page(&submit);
    assert_eq!(delivered["answer"], answer());
    assert_eq!(delivered["review"]["claims"][0], "requires review");
    assert!(delivered["draft"]
        .as_str()
        .unwrap()
        .contains("Repeat the exposure"));
    assert_eq!(h.page(&["field", "show", id])["answer"], answer());
    h.file("observation.json", r#"{"signal":7}"#);
    h.denied(&submit);
    h.denied(&["field", "show", id]);
}

#[test]
fn transfer_is_explicit_selective_and_cannot_chain_across_organizations() {
    let h = Home::new();
    h.human();
    h.ok(&["methods", "init", "night"]);
    h.ok(&["methods", "init", "day"]);
    h.file("private.txt", "private unselected notes");
    h.file("observed.txt", r#"{"signal":0}"#);
    let original = h.page(&[
        "field",
        "start",
        "personal aim",
        "--material",
        "private.txt",
        "--material",
        "observed.txt",
    ]);
    let id = original["id"].as_str().unwrap();
    let transfer = [
        "field",
        "transfer",
        id,
        "--org",
        "night",
        "--goal",
        "public aim",
        "--material",
        "S2",
    ];
    assert!(!h.run(&transfer, true).status.success());
    h.denied(&[
        "field",
        "transfer",
        id,
        "--org",
        "night",
        "--goal",
        "public aim",
        "--material",
        "S3",
    ]);
    h.denied(&["field", "show", id, "--org", "night"]);
    let shared = h.page(&transfer);
    let next = shared["id"].as_str().unwrap();
    assert_ne!(id, next);
    for hidden in [
        "private unselected notes",
        "personal aim",
        "observed.txt",
        id,
    ] {
        assert!(!shared.to_string().contains(hidden), "{hidden}");
    }
    assert_eq!(
        shared["sources"][0]["sha256"],
        original["sources"][1]["sha256"]
    );
    assert_eq!(shared["sources"].as_array().unwrap().len(), 1);
    assert_eq!(shared["sources"][0]["id"], "S1");
    let direct = h.page(&[
        "field",
        "start",
        "public aim",
        "--org",
        "night",
        "--material",
        "observed.txt",
    ]);
    assert_eq!(shared["draft"], direct["draft"]);
    assert_eq!(shared["sources"], direct["sources"]);
    for field in [
        "member",
        "roles",
        "version",
        "review",
        "missing",
        "playbooks",
    ] {
        assert_eq!(shared[field], direct[field], "{field}");
    }
    assert_eq!(shared["review"]["decision"], "undetermined");
    assert_eq!(h.page(&["field", "show", id])["goal"], "personal aim");
    h.denied(&["field", "show", next]);
    h.denied(&["field", "show", next, "--org", "day"]);
    h.denied(&[
        "field",
        "transfer",
        next,
        "--org",
        "day",
        "--goal",
        "another aim",
        "--material",
        "S1",
    ]);
    h.file("answer.json", &answer().to_string());
    let result = h.page(&[
        "field",
        "submit",
        next,
        "--org",
        "night",
        "--result",
        "answer.json",
    ]);
    assert_eq!(result["answer"], answer());
    let direct_result = h.page(&[
        "field",
        "submit",
        direct["id"].as_str().unwrap(),
        "--org",
        "night",
        "--result",
        "answer.json",
    ]);
    for field in ["draft", "answer", "review", "missing"] {
        assert_eq!(result[field], direct_result[field], "{field}");
    }
    h.file("observed.txt", r#"{"signal":1}"#);
    h.denied(&transfer);
    h.denied(&["field", "show", next, "--org", "night"]);
}

#[test]
fn bounds_and_private_state_are_enforced_before_printing_or_saving() {
    let h = Home::new();
    h.human();
    h.file("empty", "  ");
    h.file("huge", &"a".repeat(65537));
    h.file("ok", "x");
    for name in [
        "empty",
        "huge",
        ".",
        "absent",
        "../machine/engineers/default/engineer.toml",
    ] {
        h.denied(&["field", "start", "summarize", "--material", name]);
    }
    h.denied(&[
        "field",
        "start",
        "summarize",
        "--material",
        "ok",
        "--material",
        "ok",
    ]);
    h.denied(&[
        "field",
        "start",
        "summarize",
        "--org",
        "unregistered",
        "--material",
        "ok",
    ]);
    h.denied(&["field", "show", "../../engineer"]);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("ok", h.folder().join("indirect")).unwrap();
        h.denied(&["field", "start", "summarize", "--material", "indirect"]);
    }
    for n in 0..5 {
        h.file(&format!("f{n}"), &"x".repeat(65536));
    }
    h.denied(&[
        "field",
        "start",
        "summarize",
        "--material",
        "f0",
        "--material",
        "f1",
        "--material",
        "f2",
        "--material",
        "f3",
        "--material",
        "f4",
    ]);
}

#[test]
fn a_reusable_correction_can_only_seed_a_private_candidate() {
    let h = Home::new();
    h.human();
    let raw = r#"{"signal":0,"target":"local-object-5"}"#;
    h.file("data.json", raw);
    let first = h.page(&[
        "field",
        "start",
        "Correct the observation log",
        "--material",
        "data.json",
    ]);
    let submit = [
        "field",
        "submit",
        first["id"].as_str().unwrap(),
        "--result",
        "result.json",
    ];
    let mut corrected = answer();
    corrected["lesson"] = json!({
        "schema":1, "name":"missing-observations", "version":"1.0.0",
        "description":"Compare like observations only when calibrated.",
        "concepts":["A measurement and its calibration are distinct observations."],
        "invariants":["Keep a measured zero separate from missing measurements."],
        "strategies":["Check measurement availability before making a comparison."],
        "failure_modes":["A missing measurement is reported as zero."],
        "evidence":["Collect the instrument readout and an independent calibration record."],
        "examples":["Positive: retain a zero recorded with a calibration.","Counterexample: impute zero from an empty row."]
    });
    let mut exposed = corrected.clone();
    exposed["lesson"]["examples"][0] = json!(raw);
    h.file("result.json", &exposed.to_string());
    h.denied(&submit);
    exposed["lesson"]["examples"][0] = json!("Reuse local-object-5 from the original record.");
    h.file("result.json", &exposed.to_string());
    h.denied(&submit);
    h.file("result.json", &corrected.to_string());
    let result = h.page(&submit);
    assert!(result["lesson_id"]
        .as_str()
        .is_some_and(|id| !id.is_empty()));
    assert!(result["answer"].get("lesson").is_none());
    assert_eq!(result["playbooks"], first["playbooks"]);
    assert!(result["playbooks"].get("missing-observations").is_none());
    let library = h.page(&["methods", "list"]);
    assert_eq!(library["items"][0]["stage"], "private");
    assert_eq!(library["items"][0]["id"], result["lesson_id"]);
    h.ok(&["methods", "init", "night"]);
    let org = h.page(&[
        "field",
        "start",
        "Check calibration",
        "--org",
        "night",
        "--material",
        "data.json",
    ]);
    let submit = [
        "field",
        "submit",
        org["id"].as_str().unwrap(),
        "--org",
        "night",
        "--result",
        "result.json",
    ];
    exposed["lesson"]["examples"][0] = json!("Use the night organization procedure.");
    h.file("result.json", &exposed.to_string());
    h.denied(&submit);
    h.file("result.json", &corrected.to_string());
    assert_eq!(h.page(&submit)["lesson_id"], result["lesson_id"]);
    assert_eq!(
        h.page(&["methods", "list", "--org", "night"])["items"],
        json!([])
    );
}

#[test]
fn withdrawing_transfer_access_leaves_the_personal_original_intact() {
    let mut h = Home::new();
    h.selected = "lead";
    h.human();
    h.ok(&["methods", "init", "night"]);
    h.selected = "observer";
    h.human();
    h.file("reading", "signal: 7");
    let page = h.page(&["field", "start", "my reading", "--material", "reading"]);
    let id = page["id"].as_str().unwrap();
    let transfer = [
        "field",
        "transfer",
        id,
        "--org",
        "night",
        "--goal",
        "team reading",
        "--material",
        "S1",
    ];
    h.denied(&transfer);
    h.selected = "lead";
    h.ok(&[
        "methods",
        "member",
        "observer",
        "--org",
        "night",
        "--role",
        "reader",
        "--transfer",
    ]);
    h.selected = "observer";
    let team = h.page(&transfer);
    let team_id = team["id"].as_str().unwrap();
    h.selected = "lead";
    h.ok(&[
        "methods", "member", "observer", "--org", "night", "--role", "reader",
    ]);
    h.selected = "observer";
    h.denied(&transfer);
    h.denied(&["field", "show", team_id, "--org", "night"]);
    assert_eq!(h.page(&["field", "show", id])["sources"], page["sources"]);
}

#[test]
fn list_introductions_are_not_gaps_and_repeated_citations_keep_distinct_excerpts() {
    let h = Home::new();
    h.file("notes","处理方式：\n\n- 及时审阅。\n- 尊重隐私。\nReview scope:\n* All reports\nOwner:\nDeadline: unknown");
    let start = h.page(&["field", "start", "Review", "--material", "notes"]);
    assert_eq!(
        start["missing"],
        json!(["[S1:L7] Owner:", "[S1:L8] Deadline: unknown"])
    );
    h.file(
        "response",
        &json!({"claims":[{"text":"保留两项承诺。","evidence":[
        {"source":"S1","quote":"- 及时审阅。"},{"source":"S1","quote":"- 尊重隐私。"}
    ]}],"missing":[]})
        .to_string(),
    );
    let result = h.page(&[
        "field",
        "submit",
        value(&start, "id"),
        "--result",
        "response",
    ]);
    assert!(result["draft"]
        .as_str()
        .unwrap()
        .contains("[S1 · requires review]"));
    assert_eq!(
        result["answer"]["claims"][0]["evidence"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn clipped_sentences_cannot_turn_a_failed_check_into_an_excerpt() {
    let h = Home::new();
    h.file("report","该设备未通过自检。请重新送检。\n検査に合格していません。\nThe device did not pass inspection.\n");
    let start = h.page(&["field", "start", "复核单据", "--material", "report"]);
    let submit = [
        "field",
        "submit",
        start["id"].as_str().unwrap(),
        "--result",
        "result.json",
    ];
    let write =
        |quote: &str| {
            h.file("result.json", &json!({
        "claims":[{"text":quote,"evidence":[{"source":"S1","quote":quote}]}],"missing":[]
    }).to_string())
        };
    for clipped in [
        "通过自检",
        "通过自检。",
        "该设备未",
        "検査に合格",
        "pass inspection.",
    ] {
        write(clipped);
        h.denied(&submit);
    }
    for whole in [
        "该设备未通过自检。",
        "请重新送检。",
        "検査に合格していません。",
        "The device did not pass inspection.",
    ] {
        write(whole);
        assert_eq!(h.page(&submit)["review"]["claims"], json!(["excerpt"]));
    }
}

fn value<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap()
}

// A public edition created and reviewed by the publisher in its own home.
fn publish(h: &Home, name: &str) -> Value {
    let book = json!({"schema":1,"name":name,"version":"1.0.0","description":format!("Review {name}"),
        "concepts":["measurement"],"invariants":["retain measured zero"],
        "strategies":["check readings"],"failure_modes":["imputed observation"],
        "evidence":["original log"],"examples":["zero reading: keep","missing value: withhold"]});
    h.file("book", &book.to_string());
    let private = h.page(&["methods", "suggest", "book"]);
    let pending = h.page(&["methods", "submit", value(&private, "id"), "--org", "lab"]);
    let id = value(&pending, "id");
    h.ok(&[
        "methods",
        "approve",
        id,
        "--org",
        "lab",
        "--role",
        "owner",
        "--digest",
        value(&pending, "digest"),
    ]);
    let mut args = vec![
        "methods", "publish", id, "--org", "lab", "--dir", "catalog", "--book", "book", "--scope",
        "public",
    ];
    let preview = h.page(&args);
    args.extend(["--digest", value(&preview, "digest")]);
    h.page(&args)
}

#[test]
fn personal_withdrawal_keeps_the_original_review_version_but_refuses_resubmission() {
    let publisher = Home::new();
    publisher.human();
    let org = publisher.page(&["methods", "init", "lab"]);
    let dir = publisher.folder().join("catalog");
    fs::create_dir(&dir).unwrap();
    let x = publish(&publisher, "method-x");
    publish(&publisher, "method-y");

    let h = Home::new();
    h.human();
    let sync = [
        "methods",
        "sync",
        dir.to_str().unwrap(),
        "--issuer",
        value(&org, "issuer"),
    ];
    h.ok(&sync);
    let methods = h.page(&["methods", "list"]);
    for candidate in methods["items"].as_array().unwrap() {
        h.ok(&[
            "methods",
            "adopt",
            value(candidate, "id"),
            "--digest",
            value(candidate, "digest"),
            "--positive",
            "kept zero",
            "--negative",
            "withheld missing observation",
        ]);
    }
    h.file("reading", r#"{"signal":0}"#);
    h.file("result", &answer().to_string());
    let start = ["field", "start", "Inspect", "--material", "reading"];
    let initial = h.page(&start);
    assert_eq!(initial["playbooks"].as_object().unwrap().len(), 2);
    let id = value(&initial, "id");
    let submit = ["field", "submit", id, "--result", "result"];
    let saved = h.page(&submit);
    let mut plan = answer();
    plan["workflow"] = json!([
        {"id":"measure","goal":"Review reading","needs":[],"method":"method-x",
         "claims":[0],"reason":"Keep the measured zero."},
        {"id":"compare","goal":"Compare","needs":["measure"],"method":"method-y",
         "missing":[0],"reason":"Require calibration."}
    ]);
    let planned = h.page(&start);
    let planned_submit = ["field", "submit", value(&planned, "id"), "--result", "plan"];
    h.file("plan", &plan.to_string());
    let reviewed = h.page(&planned_submit);
    assert_eq!(reviewed["workflow"][0]["method"], "method-x");
    assert_eq!(reviewed["workflow"][0]["method_version"], "1.0.0");
    publisher.ok(&[
        "methods",
        "withdraw",
        value(&x, "id"),
        "--org",
        "lab",
        "--dir",
        "catalog",
        "--digest",
        value(&x, "digest"),
    ]);
    h.ok(&sync);
    let current = h.page(&start);
    assert!(current["playbooks"].get("method-x").is_none());
    assert!(current["playbooks"].get("method-y").is_some());
    assert_ne!(current["version"], initial["version"]);
    h.denied(&submit);
    let history = h.page(&["field", "show", id]);
    assert_eq!(history["version"], initial["version"]);
    assert_eq!(history["current_version"], current["version"]);
    assert_eq!(history["stale"], true);
    assert_eq!(history["answer"], saved["answer"]);
    assert_eq!(history["playbooks"], json!({}));
    assert!(history["prompt"].as_str().unwrap().contains("stale"));
    h.denied(&planned_submit);
    let archived = h.page(&["field", "show", value(&planned, "id")]);
    assert_eq!(archived["stale"], true);
    assert_eq!(archived["answer"], reviewed["answer"]);
    assert_eq!(archived["workflow"], json!([]));
    h.denied(&["field", "submit", value(&current, "id"), "--result", "plan"]);
    h.ok(&[
        "field",
        "submit",
        value(&current, "id"),
        "--result",
        "result",
    ]);
}

#[test]
fn a_goal_specific_plan_checks_material_only_and_preserves_blockers() {
    let h = Home::new();
    h.file("log", "Target: NGX\nSignal: 0\n");
    let start = h.page(&["field", "start", "Plan a comparison", "--material", "log"]);
    let id = value(&start, "id");
    let submit = ["field", "submit", id, "--result", "answer"];
    let write = |item: &Value| h.file("answer", &item.to_string());
    let result = json!({
        "claims":[
            {"text":"Target: NGX","evidence":[{"source":"S1","quote":"Target: NGX"}]},
            {"text":"Repeat the observation.","evidence":[{"source":"S1","quote":"Signal: 0"}]}
        ],
        "missing":["No calibration record.","Comparison depends on calibration."],
        "workflow":[
            {"id":"target","goal":"Identify target","needs":[],"claims":[0],"reason":"Read the target directly."},
            {"id":"repeat","goal":"Recommend next step","needs":["target"],"claims":[1],"reason":"Inspect the signal."},
            {"id":"calibrate","goal":"Check calibration","needs":["target"],"missing":[0],"reason":"Require the calibration record."},
            {"id":"compare","goal":"Compare readings","needs":["calibrate","repeat"],"missing":[1],"reason":"Wait for calibration."}
        ]
    });
    for (index, key, replacement) in [
        (0, "id", json!("")),
        (0, "goal", json!(" ")),
        (0, "reason", json!("")),
        (0, "method", json!("inactive")),
        (0, "command", json!("unexpected operation")),
        (0, "needs", json!(["repeat"])),
        (0, "needs", json!(["target"])),
        (1, "id", json!("target")),
        (1, "claims", json!([0])),
        (1, "claims", json!([2])),
        (1, "missing", json!([0])),
        (2, "missing", json!([3])),
        (3, "missing", json!([0])),
        (3, "needs", json!(["unknown"])),
    ] {
        let mut bad = result.clone();
        bad["workflow"][index][key] = replacement;
        write(&bad);
        h.denied(&submit);
    }
    let mut blocked = result.clone();
    blocked["workflow"][1]["needs"] = json!(["calibrate"]);
    blocked["workflow"].as_array_mut().unwrap().swap(1, 2);
    write(&blocked);
    h.denied(&submit);
    let mut empty = result.clone();
    empty["workflow"] = json!([]);
    write(&empty);
    h.denied(&submit);
    assert!(h.page(&["field", "show", id])["answer"].is_null());

    write(&result);
    let page = h.page(&submit);
    let replay = &page["workflow"];
    assert_eq!(replay[0]["status"], "checked");
    assert_eq!(replay[0]["review"], "excerpt");
    assert_eq!(replay[1]["review"], "requires review");
    assert_eq!(replay[1]["evidence"][0]["quote"], "Signal: 0");
    assert_eq!(
        replay[1]["evidence"][0]["sha256"],
        start["sources"][0]["sha256"]
    );
    assert_eq!(replay[1]["decision"], "undetermined");
    assert_eq!(replay[2]["status"], "blocked");
    assert_eq!(replay[2]["blockers"][0], "No calibration record.");
    assert_eq!(replay[3]["blocked_by"], json!(["calibrate"]));
    assert_eq!(&h.page(&["field", "show", id])["workflow"], replay);

    let only_gap = json!({"claims":[],"missing":["No scheduled follow-up."],
        "workflow":[{"id":"schedule","goal":"Check follow-up","needs":[],"missing":[0],"reason":"No dated plan."}]});
    write(&only_gap);
    assert_eq!(h.page(&submit)["workflow"][0]["status"], "blocked");
}
