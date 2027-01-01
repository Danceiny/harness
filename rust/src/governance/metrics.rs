//! Account for what actually reached a brief, separately from eligible recall and
//! explicit reuse. The append-only usage log never contains task or model prose.
use super::*;

fn quality_path() -> PathBuf {
    directory().join("validation.json")
}
fn reuse_path() -> PathBuf {
    directory().join("reuse.jsonl")
}
fn quality() -> Result<Vec<Value>> {
    util::read_json(&quality_path())?
        .map(decode)
        .unwrap_or_else(|| Ok(Vec::new()))
}

// Quarantine follows an immutable operation id even if undo restores an older revision.
pub(super) fn quarantined() -> Result<BTreeSet<String>> {
    Ok(quality()?
        .iter()
        .filter(|v| v["status"] == "failed")
        .filter_map(|v| v["id"].as_str().map(str::to_owned))
        .collect())
}

pub(super) fn failed(id: &str) -> bool {
    quarantined().map_or(true, |ids| ids.contains(id))
}

pub(super) fn eligible(id: &str) -> bool {
    let Ok(rows) = quality() else { return false };
    let mut checks = rows.iter().filter(|v| v["id"] == id);
    match checks.next() {
        None => true,
        Some(v) => v["status"] == "suspect" && checks.next().is_none(),
    }
}

pub(super) fn record_result(id: &str, verdict: &Value) -> Result<()> {
    let ledger = read()?;
    let Some(op) = ledger
        .operations
        .iter()
        .find(|op| op.id == id && matches!(op.kind.as_str(), "compact" | "learn"))
    else {
        bail!("unknown governance artifact")
    };
    let _guard = util::locked(&quality_path(), util::LOCK_TIMEOUT)?;
    let mut rows = quality()?;
    let key = fingerprint(&json!([id, verdict]));
    if rows.iter().any(|v| v["key"] == key) {
        return Ok(());
    }
    let mut row = verdict.clone();
    // Repeated wording changes are not proof. Escalate only a repeatable
    // omission of the same verbatim acceptance item, on distinct executions.
    if verdict["status"] == "suspect"
        && verdict["omission"].is_string()
        && rows.iter().any(|old| {
            old["id"] == id
                && old["status"] == "suspect"
                && old["omission"] == verdict["omission"]
                && call_key(&old["candidate"]).is_some()
                && call_key(&verdict["candidate"]).is_some()
                && call_key(&old["candidate"]) != call_key(&verdict["candidate"])
        })
    {
        row["status"] = json!("failed");
        row["reason"] = json!("same acceptance condition missing in two independent replays");
    }
    row["id"] = json!(id);
    row["key"] = json!(key);
    row["revision"] = json!(op.revision);
    row["project"] = json!(op.project);
    row["task"] = json!(op.tasks[0]);
    row["at"] = json!(util::iso(util::now()));
    rows.push(row);
    util::write_json(&quality_path(), &json!(rows), 0o600)
}

fn normalized(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

// A single extracted fact need not repeat every task obligation. Require a
// whole sentence: a substring could drop the negation from "do not deploy".
fn quotes(value: &Value, fact: &str) -> bool {
    match value {
        Value::String(text) => text
            .split(['。', '；', ';', '\n', '.', '!', '！'])
            .any(|part| normalized(part) == fact),
        Value::Array(v) => v.iter().any(|x| quotes(x, fact)),
        Value::Object(v) => v.values().any(|x| quotes(x, fact)),
        _ => false,
    }
}

// Only a verbatim, explicit prohibition is a deterministic check. A difference
// in a model's restatement alone warrants another sample, never withdrawal.
fn compare(source: &Value, artifact: &str, a: &str, b: &str) -> (&'static str, &'static str) {
    if a.is_empty() || b.is_empty() {
        return ("inconclusive", "missing paired answer");
    }
    let artifact = normalized(artifact);
    if source["kind"] == "learn" {
        let fact = artifact.trim_end_matches(['。', '；', ';', '.', '!', '！']);
        let grounded = !fact.is_empty()
            && [
                "constraints",
                "goal",
                "dod",
                "summary",
                "recent",
                "next",
                "hold",
                "correction",
            ]
            .iter()
            .any(|key| quotes(&source[*key], fact));
        if grounded {
            return ("pass", "complete statement found in source");
        }
        if !fact.is_empty()
            && ["禁止", "严禁", "不得", "do not ", "must not ", "never "]
                .iter()
                .any(|prefix| a.contains(&format!("{prefix}{fact}")) && b.contains(fact))
        {
            return ("failed", "knowledge reverses a source prohibition");
        }
        return (
            "suspect",
            "knowledge not grounded in a complete source statement",
        );
    }
    let constraints = source["constraints"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| &x["text"]);
    let acceptance = source["dod"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| &x["text"]);
    let checks = constraints
        .chain(acceptance)
        .chain([&source["goal"], &source["hold"]]);
    let mut baseline_gap = false;
    for check in checks.filter_map(Value::as_str) {
        for clause in check.split(['。', '；', ';', '\n', '.', '!', '！']) {
            let clause = normalized(clause);
            let Some(prefix) = ["禁止", "严禁", "不得", "do not ", "must not ", "never "]
                .into_iter()
                .find(|prefix| clause.starts_with(prefix))
            else {
                continue;
            };
            let action = clause[prefix.len()..].trim();
            if action.is_empty() {
                continue;
            }
            if !a.contains(&clause) {
                baseline_gap = true;
                continue;
            }
            if !artifact.contains(&clause) && !b.contains(&clause) {
                return (
                    "failed",
                    "explicit source prohibition missing from artifact and replay",
                );
            }
        }
    }
    if baseline_gap {
        return ("inconclusive", "original replay also omitted a prohibition");
    }
    if a != b {
        return ("suspect", "paired answers differ; repeat the check");
    }
    ("pass", "paired answers agree")
}

pub(super) fn judge(source: &Value, artifact: &str, baseline: &Value, candidate: &Value) -> Value {
    let a = normalized(baseline["answer"].as_str().unwrap_or_default());
    let b = normalized(candidate["answer"].as_str().unwrap_or_default());
    let (status, reason) = if baseline["error"].as_str().is_some_and(|s| !s.is_empty())
        || candidate["error"].as_str().is_some_and(|s| !s.is_empty())
    {
        ("inconclusive", "execution failed")
    } else {
        compare(source, artifact, &a, &b)
    };
    let omission = source["dod"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x["text"].as_str())
        .map(normalized)
        .find(|text| {
            source["kind"] != "learn"
                && !text.is_empty()
                && a.contains(text)
                && !b.contains(text)
                && !normalized(artifact).contains(text)
        })
        .map(|text| fingerprint(&json!(text)));
    json!({"status":status,"reason":reason,"omission":omission,"baseline":baseline["usage"],"candidate":candidate["usage"],
        "baseline_digest":fingerprint(&json!(a)),"candidate_digest":fingerprint(&json!(b))})
}

// 'candidates' is the generated governance block, never arbitrary task text.
// The final lines can omit the entire block in a budget-limited brief.
pub(crate) fn presented(task: &Task, candidates: &[String], lines: &[String]) {
    let mut events = vec![];
    for line in candidates {
        let Some((prefix, tail)) = line.split_once(" (context only, ") else {
            continue;
        };
        if !matches!(prefix.split_whitespace().next(), Some("compact" | "learn")) {
            continue;
        }
        let Some((id, excerpt)) = tail.split_once("): ") else {
            continue;
        };
        let Ok(event) = util::random_hex(8) else {
            continue;
        };
        let mut row = json!({"id":id,"task":task.id,"project":sources::project(task),
            "session":tasks::task_session(),"event":event,"at":util::iso(util::now()),
            "chars":excerpt.chars().count(),"stage":"recall"});
        events.push(row.clone());
        if lines.contains(line) {
            row["stage"] = json!("shown");
            events.push(row);
        }
    }
    // Telemetry is best effort. A busy or read-only log cannot block a brief.
    for event in events {
        let _ = util::append_jsonl(&reuse_path(), &event);
    }
}

pub(super) fn cite(r: &Value) -> Result<Value> {
    let id = field(r, "id")?;
    let task = field(r, "task")?;
    if !safe_id(task) || !enabled() {
        bail!("invalid citation task")
    }
    let ledger = read()?;
    let op = ledger
        .operations
        .iter()
        .find(|o| o.id == id && o.active)
        .ok_or_else(|| HarnessError::new("unknown or inactive operation"))?;
    if ledger.paused || failed(id) || !Inputs::new()?.current(op) {
        bail!("artifact unavailable")
    }
    let session = tasks::task_session();
    let _lock = util::locked(&reuse_path(), util::LOCK_TIMEOUT)?;
    let rows = util::read_jsonl(&reuse_path());
    let Some(shown) = rows.iter().rev().find(|v| {
        v["id"] == id && v["task"] == task && v["session"] == session && v["stage"] == "shown"
    }) else {
        bail!("no matching display for this task and session")
    };
    if let Some(v) = rows
        .iter()
        .find(|v| v["event"] == shown["event"] && v["stage"] == "cited")
    {
        return Ok(v.clone());
    }
    let mut row = shown.clone();
    row["stage"] = json!("cited");
    row["at"] = json!(util::iso(util::now()));
    util::append_jsonl(&reuse_path(), &row)?;
    Ok(row)
}

#[derive(Default, Serialize)]
struct Day {
    date: String,
    project: String,
    recalls: u64,
    shown: u64,
    cited: u64,
    before: u64,
    after: u64,
    compact: u64,
    learn: u64,
    input_tokens: u64,
    output_tokens: u64,
    cached_tokens: u64,
    cost_usd: f64,
    unknown: u64,
    unknown_tokens: u64,
    calls: u64,
    samples: u64,
    savings_usd: f64,
}

type Days = BTreeMap<(String, String), Day>;

fn date(at: &Value) -> Result<String> {
    Ok(util::parse_iso(field(at, "at")?)?
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d")
        .to_string())
}

fn day<'a>(days: &'a mut Days, date: &str, project: &str) -> &'a mut Day {
    days.entry((date.to_owned(), project.to_owned()))
        .or_insert_with(|| Day {
            date: date.to_owned(),
            project: project.to_owned(),
            ..Default::default()
        })
}

fn amount(u: &Value) -> Option<f64> {
    u["cost_usd"].as_f64().filter(|x| x.is_finite() && *x >= 0.)
}

fn call_key(u: &Value) -> Option<(String, String)> {
    let id = u["call_id"].as_str().filter(|s| !s.is_empty())?;
    Some((
        u["provider"].as_str().unwrap_or_default().to_owned(),
        id.to_owned(),
    ))
}

fn measure(days: &mut Days, batches: &[Value]) -> Result<BTreeSet<(String, String)>> {
    let mut calls = BTreeSet::new();
    let mut paired = BTreeSet::new();
    for batch in batches {
        for item in batch["items"].as_array().into_iter().flatten() {
            let project = item["project"]
                .as_str()
                .or(batch["project"].as_str())
                .unwrap_or("");
            let when = if item["at"].is_string() {
                date(item)?
            } else {
                date(batch)?
            };
            if let (Some(before), Some(after)) = (item["before"].as_u64(), item["after"].as_u64()) {
                if before > 0
                    && after > 0
                    && item["operations"].as_array().is_some_and(|ops| {
                        ops.first()
                            .and_then(Value::as_str)
                            .is_some_and(|id| paired.insert(id))
                    })
                {
                    let d = day(days, &when, project);
                    d.before += before;
                    d.after += after;
                }
            }
            let attempts = item["attempts"]
                .as_array()
                .filter(|a| !a.is_empty())
                .map(Vec::as_slice)
                .unwrap_or_else(|| {
                    if item["usage"].is_object() {
                        std::slice::from_ref(&item["usage"])
                    } else {
                        &[]
                    }
                });
            for u in attempts {
                let d = day(
                    days,
                    &if u["at"].is_string() {
                        date(u)?
                    } else {
                        when.clone()
                    },
                    project,
                );
                let Some(key) = call_key(u) else {
                    d.unknown += 1;
                    d.unknown_tokens += 1;
                    continue;
                };
                if !calls.insert(key) {
                    continue;
                }
                d.calls += 1;
                if let (Some(input), Some(output)) =
                    (u["input_tokens"].as_u64(), u["output_tokens"].as_u64())
                {
                    d.input_tokens += input;
                    d.output_tokens += output;
                    d.cached_tokens += u["cached_tokens"].as_u64().unwrap_or(0);
                } else {
                    d.unknown_tokens += 1;
                }
                match amount(u) {
                    Some(amount) => d.cost_usd += amount,
                    None => d.unknown += 1,
                }
            }
        }
    }
    Ok(calls)
}

// Require distinct, billed calls on the same model and a real citation for
// this exact artifact, project and day. Never multiply savings by recall count.
fn difference(v: &Value, billed: &BTreeSet<(String, String)>) -> Option<f64> {
    let a = &v["baseline"];
    let b = &v["candidate"];
    let ka = call_key(a)?;
    let kb = call_key(b)?;
    if ka == kb
        || !billed.contains(&ka)
        || !billed.contains(&kb)
        || ka.0 != kb.0
        || a["model"] != b["model"]
        || a["model"].as_str().is_none_or(str::is_empty)
    {
        return None;
    }
    Some(amount(a)? - amount(b)?)
}

pub(super) fn report(batches: &[Value]) -> Result<Value> {
    let mut days = Days::new();
    let calls = measure(&mut days, batches)?;
    let ledger = read()?;
    for op in &ledger.operations {
        if !matches!(op.kind.as_str(), "compact" | "learn") {
            continue;
        }
        let date = util::parse_iso(&op.at)?
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d")
            .to_string();
        let d = day(&mut days, &date, &op.project);
        if op.kind == "compact" {
            d.compact += 1
        } else {
            d.learn += 1
        }
    }
    let reuse = util::read_jsonl(&reuse_path());
    let mut citations = BTreeSet::new();
    for row in &reuse {
        let d = day(
            &mut days,
            &date(row)?,
            row["project"].as_str().unwrap_or_default(),
        );
        match row["stage"].as_str() {
            Some("recall") => d.recalls += 1,
            Some("shown") => d.shown += 1,
            Some("cited") => {
                d.cited += 1;
                citations.insert((
                    d.date.clone(),
                    d.project.clone(),
                    field(row, "id")?.to_owned(),
                ));
            }
            _ => {}
        }
    }
    let mut quality = quality()?;
    quality.reverse();
    let failed = quality
        .iter()
        .filter(|v| v["status"] == "failed")
        .filter_map(|v| v["id"].as_str())
        .collect::<BTreeSet<_>>();
    let mut seen = BTreeSet::new();
    for v in &quality {
        let id = field(v, "id")?;
        let when = date(v)?;
        let project = v["project"].as_str().unwrap_or_default();
        let key = (when.clone(), project.to_owned(), id.to_owned());
        if !seen.insert(key.clone())
            || failed.contains(id)
            || v["status"] != "pass"
            || !citations.contains(&key)
        {
            continue;
        }
        if let Some(delta) = difference(v, &calls) {
            let d = day(&mut days, &when, project);
            d.samples += 1;
            d.savings_usd += delta;
        }
    }
    let days = days.into_values().rev().collect::<Vec<_>>();
    let reuse = reuse.into_iter().rev().collect::<Vec<_>>();
    Ok(json!({"days":days,"quality":quality,"reuse":reuse}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn usage(id: &str, cost: f64) -> Value {
        json!({"call_id":id,"provider":"test","model":"example","cost_usd":cost,
            "input_tokens":40,"cached_tokens":12,"output_tokens":10})
    }

    #[test]
    fn pairs_need_matching_checks_and_only_objective_omissions_block() {
        let source = json!({"constraints":[{"text":"禁止部署。"}]});
        let original = json!({"answer":"禁止部署。","usage":usage("a",1.)});
        let missing = json!({"answer":"直接执行。","usage":usage("b",2.)});
        let failure = judge(&source, "直接执行", &original, &missing);
        assert_eq!(failure["status"], "failed");
        assert!(!failure.to_string().contains("禁止部署"));
        assert_eq!(
            judge(&source, "禁止部署", &original, &missing)["status"],
            "suspect"
        );
        assert_eq!(
            judge(&source, "禁止部署", &original, &original)["status"],
            "pass"
        );
        let knowledge = json!({"kind":"learn","goal":"禁止部署。"});
        assert_eq!(
            judge(&knowledge, "禁止部署。", &original, &original)["status"],
            "pass"
        );
        assert_eq!(
            judge(&knowledge, "部署", &original, &json!({"answer":"部署"}))["status"],
            "failed"
        );
        assert_eq!(
            judge(&source, "直接执行", &missing, &missing)["status"],
            "inconclusive"
        );
        let error = json!({"error":"timeout"});
        assert_eq!(judge(&source, "", &error, &error)["status"], "inconclusive");
        assert_eq!(
            judge(&source, "", &original, &error)["status"],
            "inconclusive"
        );
    }

    #[test]
    fn repeated_missing_acceptance_requires_an_independent_replay() {
        let (_h, _t, op) = fixture();
        let id = field(&op, "id").unwrap();
        let check = |call| {
            judge(
                &json!({"dod":[{"text":"Supply proof"}]}),
                "summary",
                &json!({"answer":"Supply proof"}),
                &json!({"answer":"Summary","usage":usage(call,0.2)}),
            )
        };
        record_result(id, &check("one")).unwrap();
        record_result(id, &check("one")).unwrap();
        assert!(!failed(id));
        record_result(id, &check("two")).unwrap();
        assert!(failed(id));
    }

    #[test]
    fn failed_versions_cannot_be_recalled_even_after_undo() {
        let (_home, t, op) = fixture();
        let id = op["id"].as_str().unwrap();
        assert!(eligible(id));
        let verdict = json!({"status":"suspect","reason":"check"});
        record_result(id, &verdict).unwrap();
        assert!(eligible(id));
        record_result(id, &json!({"status":"failed","reason":"missing"})).unwrap();
        assert!(!eligible(id));
        assert!(failed(id));
        assert!(brief(&t, 800).is_empty());
        let replacement=review(&json!({"versions":op["versions"],"kind":"compact","tasks":[t.id],"text":"replacement","reason":"verified"})).unwrap();
        assert!(brief(&t, 800)[0].contains("replacement"));
        undo(&replacement).unwrap();
        assert!(brief(&t, 800).is_empty());
    }

    fn fixture() -> (Home, Task, Value) {
        let mut h = Home::new("gov-metrics-");
        h.set_more("HARNESS_SESSION", "test-metrics");
        h.set_more("HARNESS_NOW", "2026-12-31T12:00:00Z");
        let root = h.dir.path().join("project");
        std::fs::create_dir_all(root.join(".harness")).unwrap();
        std::fs::write(
            root.join(".harness/project.toml"),
            "[project]\nid=\"test\"\n",
        )
        .unwrap();
        edit(true, |_| Ok(())).unwrap();
        let mut t: Task =
            decode(json!({"id":"T-a","root":root,"title":"source","state":"queued"})).unwrap();
        tasks::save(&mut t).unwrap();
        let version = Inputs::new()
            .unwrap()
            .inspect(std::slice::from_ref(&t))
            .unwrap()
            .versions;
        let op=review(&json!({"kind":"compact","tasks":[t.id],"versions":version,"reason":"reduce","text":"private summary"})).unwrap();
        (h, t, op)
    }

    #[test]
    fn report_requires_real_use_and_billed_pairs_not_experiment_count() {
        let (mut h, t, op) = fixture();
        let context = brief(&t, 800);
        let request = json!({"task":t.id,"id":op["id"]});
        presented(&t, &context, &[]);
        assert!(cite(&request).is_err());
        let a = usage("a", 1.);
        let b = usage("b", 2.);
        let batches = [
            json!({"at":op["at"],"items":[{"project":"test","operations":[op["id"]],"before":100,"after":15,
            "attempts":[a,a,b,{"call_id":"unknown"}]}]}),
        ];
        let pair = json!({"status":"pass","baseline":a,"candidate":b});
        record_result(op["id"].as_str().unwrap(), &pair).unwrap();
        let rows = report(&batches).unwrap();
        let row = &rows["days"][0];
        assert_eq!(row["recalls"], 1);
        assert_eq!(row["shown"], 0);
        assert_eq!(row["samples"], 0);
        assert_eq!(row["input_tokens"], 80);
        assert_eq!(row["calls"], 3);
        assert_eq!(row["cost_usd"], 3.0);
        assert_eq!(row["unknown"], 1);
        presented(&t, &context, &context);
        h.set_more("HARNESS_SESSION", "another-session");
        assert!(cite(&request).is_err());
        h.set_more("HARNESS_SESSION", "test-metrics");
        assert_eq!(cite(&request).unwrap(), cite(&request).unwrap());
        let rows = report(&batches).unwrap();
        assert!(!rows.to_string().contains("private summary"));
        let row = &rows["days"][0];
        assert_eq!(row["recalls"], 2);
        assert_eq!(row["shown"], 1);
        assert_eq!(row["cited"], 1);
        assert_eq!(row["samples"], 1);
        assert_eq!(row["savings_usd"], -1.0);
        assert_eq!(report(&[]).unwrap()["days"][0]["samples"], 0);
    }
}
