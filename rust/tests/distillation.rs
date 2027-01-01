//! Exercise the installed command boundary with synthetic originals only.
use harness::util::{digest, random_hex};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

struct Pilot(PathBuf);
impl Drop for Pilot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn private(path: &Path, body: &Value) {
    fs::write(path, body.to_string()).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

const UNTIL: i64 = 4_102_444_800;
impl Pilot {
    fn new() -> Self {
        let temp =
            std::env::temp_dir().join(format!("harness-distill-{}", random_hex(12).unwrap()));
        fs::create_dir(&temp).unwrap();
        let pilot = Self(temp.canonicalize().unwrap());
        for d in [pilot.repo().join(".harness"), pilot.local(), pilot.vault()] {
            fs::create_dir_all(&d).unwrap();
            fs::set_permissions(&d, fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::write(
            pilot.repo().join(".harness/project.toml"),
            "[project]\nid=\"demo\"\nname=\"demo\"\n",
        )
        .unwrap();
        fs::write(
            pilot.local().parent().unwrap().join("engineer.toml"),
            "[auth]\nchannels = [\"fixture\"]\n",
        )
        .unwrap();
        private(&pilot.vault().join("withdrawn.json"), &json!([]));
        pilot
    }
    fn repo(&self) -> PathBuf {
        self.0.join("repo")
    }
    fn local(&self) -> PathBuf {
        self.0.join("machine/engineers/default/distillation")
    }
    fn vault(&self) -> PathBuf {
        self.0.join("vault")
    }
    fn as_role(&self, who: &str, roles: &[&str]) {
        let client = json!({"org":"org","project":"demo","checkout":self.repo(),"host":"claude",
            "auto_publish":who=="automatic","auto_tick":who=="background","principal":who,"device":"test-device","revision":"v1","expires_at":UNTIL,"vault":self.vault(),
            "capture":["prompt","question","selection","free_text","answer"]});
        private(&self.local().join("client.json"), &client);
        private(
            &self.vault().join("access.json"),
            &json!({"org":"org","project":"demo",
            "revision":"v1","expires_at":UNTIL,
            "calibration":{"min_groups":2,"min_gain":0.1,"repeats":2},
            "grants":{(digest(&client.to_string(),64)):{"roles":roles}}}),
        );
    }
    fn cli(&self, args: &[&str], request: Value, pass: bool) -> String {
        self.run_as(args, request, pass, "fixture")
    }
    fn run_as(&self, args: &[&str], request: Value, pass: bool, channel: &str) -> String {
        let mut child = Command::new(env!("CARGO_BIN_EXE_harness"))
            .current_dir(self.repo())
            .args(args)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("HARNESS_HUMAN_CHANNEL", channel)
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("machine"))
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HARNESS_UPDATE", "off")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child
            .stdin
            .take()
            .unwrap()
            .write_all(request.to_string().as_bytes());
        let output = child.wait_with_output().unwrap();
        let out = String::from_utf8(output.stdout).unwrap();
        let err = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.success(), pass, "{args:?} {out} {err}");
        if !pass {
            assert!(!format!("{out}{err}").contains("私人原文"));
            assert!(out.trim().is_empty());
        }
        out
    }
    fn call(&self, input: Value) -> Value {
        let raw = self.cli(&["distill"], input, true);
        serde_json::from_str(&raw).unwrap_or_else(|_| panic!("unexpected output {raw}"))
    }
    fn reject(&self, input: Value) {
        self.cli(&["distill"], input, false);
    }
    fn tick(&self) -> Value {
        serde_json::from_str(&self.cli(&["distill", "--tick"], Value::Null, true)).unwrap()
    }
    fn prompt(&self, id: &str, body: &str) {
        self.cli(
            &["hook", "prompt", "--agent", "claude"],
            json!({"session_id":"s","cwd":self.repo(),"prompt":body,"message_id":id}),
            true,
        );
    }
    fn pending(&self) -> Vec<PathBuf> {
        fs::read_dir(self.local())
            .unwrap()
            .map(|r| r.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("pending-")
            })
            .collect()
    }
}

#[test]
fn originals_survive_inbox_truncation_offline_delivery_retry_and_withdrawal() {
    let p = Pilot::new();
    p.switch("--off");
    p.prompt("disabled", "确定吗？");
    assert!(!p.local().join("local").exists());
    p.switch("--on");
    assert!(p.pending().is_empty());
    p.as_role("owner", &["upload", "review", "withdraw", "receipt"]);
    let original = format!(
        " {}\n私人原文🙂 第一次呢？ 你只查了第二次，怎么确定？  ",
        "长".repeat(4100)
    );
    p.prompt("first", &original);
    let first = p.pending().pop().expect("local capture before delivery");
    let copy = fs::read(&first).unwrap();
    let event: Value = serde_json::from_slice(&copy).unwrap();
    assert_eq!(event["body"], original);
    let request = json!({"op":"snapshot","decision":event["decision"],"cutoff":UNTIL});
    assert!(!p.vault().join("state.json").exists());
    let auth = p.vault().join("access.json");
    fs::rename(&auth, p.vault().join("offline")).unwrap();
    assert_eq!(p.tick()["held"], 1);
    assert!(first.exists());
    fs::rename(p.vault().join("offline"), &auth).unwrap();
    assert_eq!(p.tick()["archived"], 1);
    // Restore an unacknowledged copy, then deliver the same host event
    // again and a distinct user question with identical text.
    private(&first, &event);
    p.prompt("first", &original);
    p.prompt("second", &original);
    assert_eq!(p.tick()["archived"], 3);
    let view = p.call(request.clone());
    assert_eq!(view["exact_messages"], 2);
    assert_eq!(view["events"][0]["body"], original);
    let item = &view["events"][0];
    let ranges = item["questions"].as_array().unwrap();
    assert_eq!(ranges.len(), 2);
    for q in ranges {
        let s = q["start_byte"].as_u64().unwrap() as usize;
        let e = q["end_byte"].as_u64().unwrap() as usize;
        assert!(original[s..e].ends_with('？'));
    }
    let receipt = p.call(json!({"op":"receipt","key":item["key"]}));
    assert_eq!(receipt["digest"], digest(&original, 40));
    p.prompt("first", "同键异文？");
    assert_eq!(p.tick()["rejected"], 1);
    let state = p.vault().join("state.json");
    let previous = fs::read(&state).unwrap();
    p.as_role("member", &["use"]);
    p.reject(request.clone());
    p.reject(
        json!({"op":"snapshot","principal":"owner","cutoff":UNTIL,"decision":event["decision"]}),
    );
    p.as_role("owner", &["upload", "review", "withdraw", "receipt"]);
    assert_eq!(
        p.call(json!({"op":"withdraw","root":event["root"]}))["blocked"],
        true
    );
    fs::write(&state, previous).unwrap();
    private(&first, &event);
    assert_eq!(p.tick()["rejected"], 1);
    let remaining = p.call(request);
    assert_eq!(remaining["exact_messages"], 1);
    assert_ne!(remaining["events"][0]["root"], event["root"]);
}

fn question(id: &str, root: &str) -> Value {
    json!({"op":"ingest","event":{"message_id":id,"revision":"1","actor":"user","kind":"prompt",
        "decision":"order","root":root,"observed_at":100,"body":"为什么只看第二次？"}})
}

fn trial(id: &str, version: &Value) -> Value {
    json!({"op":"evaluate","decision":"order","version":version,
        "round":{"id":id,"min_groups":2,"min_gain":0.1,"repeats":2,
        "cases":[
            {"root":format!("{id}-1"),"incident":"one","complete":false,"can_check":true,
              "expected":"check","evidence":format!("{id}-receipt1")},
            {"root":format!("{id}-2"),"incident":"two","complete":true,"can_check":true,
              "expected":"proceed","evidence":format!("{id}-receipt2")}]}})
}

#[test]
fn only_a_new_independent_replay_can_restore_withdrawn_advice() {
    let p = Pilot::new();
    let writer = [
        "import", "attest", "group", "propose", "memory", "review", "verify",
    ];
    p.as_role("writer", &writer);
    p.call(question("q1", "first"));
    p.call(json!({"op":"explore","decision":"order","scope":"payment"}));
    let memory = json!({"op":"memory","decision":"order"});
    assert_eq!(p.call(memory.clone())["status"], "pending");
    p.call(question("q2", "second"));
    let observe = |id: &str, observed: Value| {
        json!({"op":"evidence","id":id,"decision":"order",
        "root":id,"coverage":{"expected":["A","B"],"observed":observed,"valid_until":UNTIL}})
    };
    p.reject(observe("first", json!(["B"])));
    p.call(observe("query", json!(["B"])));
    assert_eq!(p.call(memory.clone())["status"], "incomplete");
    p.call(observe("statement", json!(["A", "B"])));
    let fact = p.call(memory);
    assert_eq!(fact["status"], "complete");
    assert_eq!(fact["questions"], 2);
    let past = p.call(json!({"op":"snapshot","decision":"order","cutoff":100}));
    assert_eq!(past["events"].as_array().unwrap().len(), 2);
    let candidate = json!({"op":"candidate","decision":"order"});
    let version = p.call(candidate.clone())["version"].clone();
    assert!(version.is_string());
    p.reject(trial("r1", &version));
    p.as_role("judge", &["verify", "shadow"]);
    let seal = json!({"op":"shadow","decision":"order","version":version,"root":"held","complete":false,"can_check":true});
    assert_eq!(p.call(seal.clone()), json!({"sealed":true}));
    p.reject(seal);
    let verdict = p.call(trial("r1", &version));
    assert_eq!(verdict["passed"], true, "{verdict}");
    assert_eq!(verdict["surpasses_team"], false);
    let publish =
        json!({"op":"publish","decision":"order","version":version,"digest":verdict["digest"]});
    p.reject(publish.clone());
    p.as_role("release", &["publish", "withdraw", "use"]);
    let mut changed = publish.clone();
    changed["version"] = json!("changed");
    p.reject(changed);
    p.call(publish.clone());
    let recall = json!({"op":"recall","scope":"payment","complete":false,"can_check":true});
    assert_eq!(p.call(recall.clone())["action"], "check");
    assert_eq!(
        p.call(json!({"op":"recall","scope":"payment","complete":true,"can_check":true}))["action"],
        "proceed"
    );
    assert_eq!(
        p.call(json!({"op":"withdraw","root":"second"}))["retired"],
        1
    );
    p.reject(publish);
    assert!(p.call(recall.clone()).is_null());
    p.as_role("writer", &writer);
    p.reject(question("rewrite", "second"));
    p.call(observe("spec", json!(["A", "B"])));
    let newer = p.call(candidate)["version"].clone();
    assert_ne!(version, newer);
    p.as_role("judge", &["verify"]);
    let reevaluated = p.call(trial("fresh", &newer));
    assert_eq!(reevaluated["passed"], true);
    p.as_role("automatic", &["publish", "use"]);
    assert_eq!(p.tick()["published"], 1);
    assert_eq!(p.tick()["published"], 0);
    assert_eq!(p.call(recall)["version"], newer);
}

#[test]
fn the_background_worker_preserves_separate_fragments_and_drops_system_text() {
    let p = Pilot::new();
    p.as_role("background", &["upload", "review"]);
    let left = "  第一次呢？";
    let right = " 第二次呢？  ";
    let notice = "<system-reminder>INJECTED_FOREIGN_TEXT?</system-reminder>\
<agent-message from=\"x\">\nINJECTED_FOREIGN_TEXT?\n</agent-message>\
<system-reminder>INJECTED_FOREIGN_TEXT?</system-reminder>";
    p.prompt("fragment", &format!("{left}{notice}{right}"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while !p.pending().is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "background worker left pending events"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let decisions = p.call(json!({"op":"decisions"}));
    let list = decisions["decisions"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    let view = p.call(json!({"op":"snapshot","decision":list[0],"cutoff":UNTIL}));
    assert_eq!(view["exact_messages"], 1);
    let events = view["events"].as_array().unwrap();
    assert_eq!(events.len(), 2);
    assert!(events
        .iter()
        .any(|e| e["body"] == left && e["source_start"] == 0));
    assert!(events
        .iter()
        .any(|e| e["body"] == right && e["source_start"] == left.len() + notice.len()));
    assert!(view["gaps"].as_array().unwrap().contains(&json!("missing")));
    assert!(!fs::read_to_string(p.vault().join("state.json"))
        .unwrap()
        .contains("INJECTED_FOREIGN_TEXT"));
}

#[test]
fn changing_the_client_or_grant_does_not_expand_authority() {
    let p = Pilot::new();
    p.as_role("writer", &["import", "review"]);
    p.call(question("first", "source"));
    let read = json!({"op":"snapshot","decision":"order","cutoff":UNTIL});
    let config = p.local().join("client.json");
    let mut profile: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    profile["principal"] = json!("other");
    private(&config, &profile);
    p.reject(read.clone());
    p.as_role("writer", &["import", "review"]);
    fs::set_permissions(&config, fs::Permissions::from_mode(0o644)).unwrap();
    p.reject(read.clone());
    p.as_role("writer", &["import", "review"]);
    fs::remove_file(p.vault().join("withdrawn.json")).unwrap();
    p.reject(read);
}

#[test]
fn structured_selection_is_never_attributed_as_a_user_question() {
    let plugin: Value = serde_json::from_str(include_str!("../../hooks/hooks.json")).unwrap();
    let hook = &plugin["hooks"]["PostToolUse"][0];
    assert!(hook["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .ends_with(" hook post-tool --agent claude"));
    let matcher = hook["matcher"].as_str().unwrap();
    for tool in ["AskUserQuestion", "AskQuestion"] {
        assert_eq!(matcher.split('|').filter(|name| *name == tool).count(), 1);
    }
    let p = Pilot::new();
    p.as_role("owner", &["upload", "review"]);
    let event = json!({"session_id":"s","cwd":p.repo(),"message_id":"item","tool_name":"AskUserQuestion",
        "tool_input":{"questions":[{"question":"确定吗？","options":[{"label":"可以？"}]}]},
        "tool_response":{"answers":{"确定吗？":{"selected":"可以？","free_text":"为什么只查第二次？"}}}});
    p.cli(&["hook", "post-tool", "--agent", "claude"], event, true);
    assert_eq!(p.tick()["archived"], 3);
    let rows = p.call(json!({"op":"decisions"}));
    let view = p.call(json!({"op":"snapshot","decision":rows["decisions"][0],"cutoff":UNTIL}));
    let events = view["events"].as_array().unwrap();
    let direct: Vec<_> = events
        .iter()
        .filter(|e| !e["questions"].as_array().unwrap().is_empty())
        .collect();
    assert_eq!(direct.len(), 1);
    assert_eq!(direct[0]["body"], "为什么只查第二次？");
    assert!(events
        .iter()
        .any(|e| e["actor"] == "selection" && e["body"] == "可以？"));
    assert!(events
        .iter()
        .any(|e| e["actor"] == "assistant" && e["body"] == "确定吗？"));
}

#[test]
fn an_unwritable_archive_never_acknowledges_delivery() {
    let p = Pilot::new();
    p.as_role("owner", &["upload"]);
    let state = p.vault().join("state.json");
    fs::create_dir(&state).unwrap();
    p.prompt("offline", "第一次呢？");
    assert_eq!(p.tick()["held"], 1);
    assert_eq!(p.pending().len(), 1);
    fs::remove_dir(&state).unwrap();
    assert_eq!(p.tick()["archived"], 1);
    assert!(p.pending().is_empty());
}

#[test]
fn same_second_out_of_order_delivery_never_exposes_a_future_or_unrelated_answer() {
    let p = Pilot::new();
    p.as_role("reviewer", &["import", "review", "withdraw"]);
    let mut key = Value::Null;
    for (id, seq, session, text) in [
        ("later", Some(4), "s", "已查明 A"),
        ("other", Some(1), "different", "另一条会话"),
        ("unknown", None, "s", "无法确定顺序"),
        ("q", Some(3), "s", "第二项呢？"),
        ("first", Some(1), "s", "第一次呢？"),
        ("reply", Some(2), "s", "目前只查了 B"),
    ] {
        let mut request = question(id, id);
        let e = &mut request["event"];
        e["session"] = json!(session);
        e["body"] = json!(text);
        e["source_seq"] = json!(seq);
        if id == "q" {
            e["parent"] = json!("reply");
        } else if id != "first" {
            e["actor"] = json!("assistant");
            e["kind"] = json!("answer");
        }
        let receipt = p.call(request);
        if id == "q" {
            key = receipt["event_key"].clone();
        }
    }
    assert!(key.is_string());
    let request = json!({"op":"snapshot","decision":"order","cutoff":UNTIL,"through":key});
    let snapshot = p.call(request.clone());
    let rows = snapshot["events"].as_array().unwrap();
    assert_eq!(snapshot["as_of"], 100);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["visible_refs"], json!([]));
    assert_eq!(rows[2]["parent_ref"], rows[1]["key"]);
    assert_eq!(
        rows[2]["visible_refs"],
        json!([rows[0]["key"], rows[1]["key"]])
    );
    assert_eq!(rows[2]["body"], "第二项呢？");
    let mut early = request.clone();
    early["cutoff"] = json!(99);
    assert!(p.call(early).is_null());
    p.call(json!({"op":"withdraw","root":"q"}));
    assert!(p.call(request).is_null());
}

#[test]
fn an_independent_counterexample_improves_a_live_rule_only_after_a_fresh_paired_replay() {
    let p = Pilot::new();
    let propose = |decision: &str, gap_irrelevant: bool| {
        p.as_role(
            "writer",
            &[
                "import",
                "attest",
                "group",
                "propose",
                "memory",
                "read_evidence",
            ],
        );
        let mut prompt = question(decision, decision);
        prompt["event"]["decision"] = json!(decision);
        p.call(prompt);
        p.call(json!({"op":"explore","decision":decision,"scope":"payment"}));
        let fact = json!({"op":"knowledge","decision":decision});
        assert!(p.call(fact.clone()).is_null());
        p.call(
            json!({"op":"evidence","decision":decision,"id":format!("{decision}-proof"),
            "root":format!("{decision}-source"),"coverage":{"expected":["A","B"],
            "observed":["B"],"gap_irrelevant":gap_irrelevant,"valid_until":UNTIL}}),
        );
        let knowledge = p.call(fact.clone());
        assert_eq!(knowledge["missing"], json!([digest("A", 40)]));
        assert_eq!(knowledge["observed"], json!([digest("B", 40)]));
        p.as_role("proposer", &["memory", "propose"]);
        p.reject(fact);
        p.call(json!({"op":"candidate","decision":decision}))
    };
    let old = propose("order", false);
    p.as_role("judge", &["verify"]);
    let first = p.call(trial("original", &old["version"]));
    assert_eq!(first["passed"], true);
    p.as_role("publisher", &["publish"]);
    p.call(json!({"op":"publish","decision":"order","version":old["version"],"digest":first["digest"]}));

    let next = propose("counter", true);
    assert_eq!(next["parent"], old["version"]);
    assert_eq!(next["rule"], "check_material_coverage");
    let recall = json!({"op":"recall","scope":"payment","complete":false,"can_check":false,
                       "gap_irrelevant":true});
    p.as_role("reader", &["use"]);
    assert_eq!(p.call(recall.clone())["action"], "ask");
    p.as_role("judge", &["verify"]);
    let mut test = trial("missing-control", &next["version"]);
    test["decision"] = json!("counter");
    assert_eq!(p.call(test)["passed"], false);
    let mut test = trial("with-control", &next["version"]);
    test["decision"] = json!("counter");
    test["round"]["cases"].as_array_mut().unwrap().push(json!({"root":"new3","incident":"three",
        "complete":false,"can_check":false,"gap_irrelevant":true,"expected":"proceed","evidence":"third"}));
    let verdict = p.call(test);
    assert_eq!(verdict["passed"], true, "{verdict}");
    assert_eq!(verdict["baseline_correct"], 2);
    assert_eq!(verdict["candidate_correct"], 3);
    assert_eq!(verdict["surpasses_team"], false);
    p.as_role("automatic", &["publish", "use", "feedback"]);
    assert_eq!(p.tick()["published"], 1);
    assert_eq!(p.call(recall.clone())["action"], "proceed");
    assert_eq!(
        p.call(json!({"op":"recall","scope":"payment","complete":false,"can_check":false}))
            ["action"],
        "ask"
    );
    p.call(
        json!({"op":"feedback","decision":"another","scope":"payment","version":next["version"],
        "feedback":{"adopted":true,"checked":true,"corrected":true,"major_miss":true,
        "latency_ms":1,"outcome_root":"miss"}}),
    );
    assert_eq!(p.call(recall)["version"], old["version"]);
}

impl Pilot {
    fn switch(&self, flag: &str) -> Value {
        serde_json::from_str(&self.cli(&["distill", flag], Value::Null, true)).unwrap()
    }
    fn local_dir(&self) -> PathBuf {
        let dirs: Vec<_> = fs::read_dir(self.local().join("local"))
            .unwrap()
            .map(|d| d.unwrap().path())
            .collect();
        assert_eq!(dirs.len(), 1);
        dirs[0].clone()
    }
    fn codex(&self, session: &str, id: &str, text: &str) -> String {
        self.cli(
            &["hook", "prompt", "--agent", "codex"],
            json!({"cwd":self.repo(),"session_id":session,"message_id":id,"prompt":text}),
            true,
        )
    }
    fn files(&self, area: &str) -> Vec<PathBuf> {
        fs::read_dir(self.local_dir().join(area))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect()
    }
}
#[test]
fn default_original_is_sealed_and_scoped_and_withdrawal_survives_redelivery() {
    let p = Pilot::new();
    let text = format!("{}\n私人原文🙂 怎么证明？  第一次呢？  ", "长".repeat(4100));
    p.codex("one", "stable", &text);
    p.codex("one", "stable", &text);
    p.tick();
    let status = p.switch("--status");
    assert_eq!(status["mode"], "local");
    assert_eq!(status["questions"], 2);
    assert!(!status.to_string().contains("私人原文"));
    assert_eq!(p.files("records").len(), 1);
    assert!(p.files("pending").is_empty());
    let saved = p.files("records").pop().unwrap();
    assert!(!fs::read_to_string(&saved).unwrap().contains("私人原文"));
    assert_eq!(
        fs::metadata(&saved).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let d = p.call(json!({"op":"decisions"}))["decisions"][0].clone();
    let request = json!({"op":"snapshot","decision":d,"cutoff":UNTIL});
    p.run_as(&["distill"], request.clone(), false, "");
    let snap = p.call(request.clone());
    assert_eq!(snap["events"][0]["body"], text);
    assert_eq!(snap["exact_messages"], 1);
    assert_eq!(p.call(json!({"op":"memory","decision":d}))["questions"], 2);
    assert!(p.call(json!({"op":"knowledge","decision":d})).is_null());
    let original_path = p.repo().join(".harness/project.toml");
    let cfg = fs::read(&original_path).unwrap();
    fs::write(
        &original_path,
        "[project]\nid=\"another\"\nname=\"other\"\n",
    )
    .unwrap();
    assert_eq!(p.switch("--status")["questions"], 0);
    fs::write(original_path, cfg).unwrap();
    let withdraw = json!({"op":"withdraw","root":snap["events"][0]["root"]});
    p.run_as(&["distill"], withdraw.clone(), false, "");
    p.switch("--off");
    p.cli(&["distill"], request.clone(), false);
    p.call(withdraw);
    assert!(!saved.exists());
    assert_eq!(p.switch("--status")["enabled"], false);
    p.switch("--on");
    p.codex("one", "stable", &text);
    p.tick();
    assert_eq!(p.switch("--status")["questions"], 0);
    assert_eq!(p.call(request)["events"], json!([]));
}
#[test]
fn automatic_advice_depends_on_distinct_decisions_and_is_never_verbatim() {
    let p = Pilot::new();
    let mut first = None;
    for i in 0..3 {
        let session = format!("s-{i}");
        p.codex(&session, "a", "私人原文 请检查回滚条件？");
        p.tick();
        if i == 0 {
            first = Some(p.call(json!({"op":"decisions"}))["decisions"][0].clone());
        }
        if i < 2 {
            assert!(p.switch("--status")["advice"].is_null());
        }
    }
    let result = p.switch("--status");
    assert_eq!(result["replay"]["hits"], 1, "{result}");
    let tip = result["advice"].as_str().unwrap();
    let next: Value = serde_json::from_str(&p.codex("s-4", "next", "下一步")).unwrap();
    let next = next["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(next.contains(tip), "{next}");
    assert!(!next.contains("私人原文"));
    assert!(!p
        .codex("s-4", "again", "然后呢？")
        .contains("Local question pattern"));
    let snap = p.call(json!({"op":"snapshot","decision":first,"cutoff":UNTIL}));
    p.call(json!({"op":"withdraw","root":snap["events"][0]["root"]}));
    assert!(p.switch("--status")["advice"].is_null());
}
#[test]
fn local_retention_removes_old_sources_and_prevents_resurrection() {
    let p = Pilot::new();
    p.prompt("past", "还有呢？");
    p.tick();
    let record = p.files("records").pop().unwrap();
    let backup = fs::read(&record).unwrap();
    fs::File::options()
        .write(true)
        .open(&record)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();
    assert_eq!(
        p.tick()["questions"],
        1,
        "no automatic expiry unless chosen"
    );
    let args = ["distill", "--keep-days", "7"];
    p.run_as(&args, Value::Null, false, "");
    assert!(record.exists());
    p.cli(&args, Value::Null, true);
    assert!(!record.exists());
    fs::write(&record, backup).unwrap();
    assert_eq!(p.call(json!({"op":"decisions"}))["decisions"], json!([]));
    assert_eq!(p.tick()["questions"], 0);
    assert!(!record.exists());
    p.prompt("past", "还有呢？");
    p.tick();
    assert_eq!(p.switch("--status")["questions"], 0);
}
#[test]
fn disabled_storage_and_malformed_org_configuration_never_fall_back_to_personal_capture() {
    let p = Pilot::new();
    let cfg = p.local().parent().unwrap().join("engineer.toml");
    let original = fs::read(&cfg).unwrap();
    fs::write(&cfg, "[inbox]\nmax_chars=-1\n").unwrap();
    p.prompt("inbox", "私人原文呢？");
    assert!(!p.local().join("local").exists());
    fs::write(cfg, original).unwrap();
    private(&p.local().join("client.json"), &json!({}));
    p.prompt("blocked", "私人原文呢？");
    let status = p.switch("--status");
    assert_eq!(status["mode"], "organization");
    assert_eq!(status["enabled"], false);
    assert!(!p.local().join("local").exists());
    assert!(p.pending().is_empty());
    p.as_role("owner", &["upload", "review"]);
    assert_eq!(p.switch("--status")["auto_tick"], false);
    p.prompt("managed", "私人原文呢？");
    assert_eq!(p.pending().len(), 1);
    assert!(!p.local().join("local").exists());
}
#[test]
fn local_failure_cannot_corrupt_an_original_or_decide_that_upload_succeeded() {
    let p = Pilot::new();
    p.prompt("stable", "私人原文呢？");
    p.tick();
    let name = p.files("records").pop().unwrap();
    let bytes = fs::read(&name).unwrap();
    p.prompt("stable", "改写成其他问题？");
    p.tick();
    assert_eq!(p.switch("--status")["conflict"], true);
    assert_eq!(fs::read(&name).unwrap(), bytes);
    fs::write(&name, "\"not-ciphertext\"").unwrap();
    p.prompt("stable", "私人原文呢？");
    p.cli(&["distill", "--tick"], Value::Null, false);
    assert_eq!(p.files("pending").len(), 1);
    fs::write(name, bytes).unwrap();
    p.tick();
    assert_eq!(p.files("pending").len(), 0);
    assert_eq!(p.switch("--status")["questions"], 1);
}

#[test]
fn unreadable_batches_do_not_block_new_originals() {
    let p = Pilot::new();
    p.tick();
    let dir = p.local_dir();
    fs::write(dir.join("wake"), "").unwrap();
    for n in 0..256 {
        private(
            &dir.join(format!("pending/{n:040x}-old.box")),
            &json!("damaged"),
        );
    }
    p.prompt("stable", "还可以继续保存吗？");
    p.tick();
    p.tick();
    assert_eq!(p.files("records").len(), 1);
    assert_eq!(p.files("pending").len(), 256);
    assert_eq!(p.switch("--status")["advice"], Value::Null);
}

#[test]
fn managed_defaults_wake_delivery_only_for_the_active_grant() {
    let p = Pilot::new();
    p.as_role("writer", &["upload", "review"]);
    let client = p.local().join("client.json");
    let old = fs::read_to_string(&client).unwrap();
    p.prompt("queued", "原授权问题？");
    let mut c: Value = serde_json::from_str(&old).unwrap();
    c.as_object_mut().unwrap().remove("auto_tick");
    c.as_object_mut().unwrap().remove("auto_publish");
    private(&client, &c);
    let access = p.vault().join("access.json");
    let mut grants: Value = serde_json::from_slice(&fs::read(&access).unwrap()).unwrap();
    let active = digest(&c.to_string(), 64);
    grants["grants"] = json!({(active.clone()):{"roles":["upload","review"]}});
    private(&access, &grants);
    let status = p.switch("--status");
    assert_eq!(status["auto_tick"], true);
    assert_eq!(
        status["auto_publish"], false,
        "no implicit publication role"
    );
    assert_eq!(status["pending_other_profiles"], 1);
    let start = std::time::Instant::now();
    p.prompt("new", "当前授权问题？");
    loop {
        let current = p.switch("--status");
        if current["pending"] == 0 {
            break;
        }
        assert!(start.elapsed().as_secs() < 60, "{current}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let stored = fs::read_to_string(p.vault().join("state.json")).unwrap();
    assert!(stored.contains("当前授权问题"));
    assert!(!stored.contains("原授权问题"));
    assert_eq!(p.pending().len(), 1);
    grants["grants"][&active]["roles"] = json!(["publish"]);
    private(&access, &grants);
    assert_eq!(p.switch("--status")["auto_publish"], true);
}

#[test]
fn stable_tool_use_ids_prevent_duplicate_structured_free_text() {
    let p = Pilot::new();
    let item = json!({"session_id":"s","cwd":p.repo(),"tool_use_id":"t",
    "tool_name":"AskUserQuestion","tool_input":{"questions":[{"question":"要继续吗？","options":[{"label":"继续"}]}]},
    "tool_response":{"answers":{"要继续吗？":{"selected":"继续","free_text":"成本是多少？"}}}});
    for _ in 0..2 {
        p.cli(
            &["hook", "post-tool", "--agent", "claude"],
            item.clone(),
            true,
        );
    }
    p.tick();
    let status = p.switch("--status");
    assert_eq!(status["questions"], 1);
    assert_eq!(status["unstable_ids"], 0);
    assert_eq!(status["observations"], 3);
    assert_eq!(status["patterns"][0]["topic"], "cost");
}

#[test]
fn approval_preflight_codex_retry_offers_one_form_and_never_executes() {
    let p = Pilot::new();
    let home = p.local().parent().unwrap().to_owned();
    fs::write(home.join("policy.toml"), "[defaults]\nauto_after=0\n").unwrap();
    let command = "gh pr merge 42 --repo acme/shop --squash --match-head-commit aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let run = |args: &[&str], payload: Value, code: i32| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_harness"))
            .current_dir(p.repo())
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("HOME", p.0.join("user"))
            .env("HARNESS_HOME", p.0.join("machine"))
            .env("HARNESS_UPDATE", "off")
            .env("CODEX_THREAD_ID", "fixture")
            .env("HARNESS_NOW", "2026-12-25T02:00:00Z")
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if !payload.is_null() {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(payload.to_string().as_bytes())
                .unwrap();
        }
        let output = child.wait_with_output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.status.code(), Some(code), "{text}");
        text
    };
    let first = run(
        &[
            "auth",
            "request",
            "shared-change",
            "--what",
            "land changes",
            "--scope",
            "pull-request-merge:acme/shop",
            "--command",
            command,
        ],
        Value::Null,
        3,
    );
    assert!(first.contains("present_request"), "{first}");
    let second = run(
        &["hook", "pre-tool", "--agent", "codex"],
        json!({"hook_event_name":"PreToolUse","session_id":"fixture",
        "cwd":p.repo(),"tool_name":"Bash","tool_input":{"command":command}}),
        2,
    );
    assert!(
        !second.contains("present_request") && second.contains("auth wait"),
        "{second}"
    );
    let ledger: Value = serde_json::from_slice(&fs::read(home.join("auth.json")).unwrap()).unwrap();
    let requests = ledger["requests"].as_object().unwrap();
    assert_eq!(requests.len(), 1);
    let (id, row) = requests.iter().next().unwrap();
    assert!(first.contains(id) && second.contains(id));
    assert_eq!(row["state"], "pending");
    let report: Value = serde_json::from_str(&run(&["auth", "replay"], Value::Null, 0)).unwrap();
    assert_eq!(
        report["observed_preflight"]["requests_with_repeat_form_held"],
        1
    );
    assert!(report["interruptions_saved"].is_null());
}
