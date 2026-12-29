//! Keep originals in the private task packet. Only the checked public manifest
//! crosses the GitHub boundary, under a separate authorization for its version.
mod forms;
mod publish;
use crate::{auth, bail, cli::Args, commands, evidence, handoff, inbox, tasks, util};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
use util::{HarnessError, Result};
type Fields = BTreeMap<String, String>;
type Manifest = Vec<(String, String, String)>;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    id: String,
    repo: String,
    #[serde(default)]
    investigated: bool,
    #[serde(default)]
    sources: Vec<String>,
    issues: Vec<Draft>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    id: String,
    kind: String,
    title: String,
    fields: Fields,
    #[serde(default)]
    covers: Vec<String>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Report {
    digest: String,
    accept: bool,
    findings: Fields,
}

fn read(p: &Path) -> Result<String> {
    fs::read_to_string(p).map_err(|e| HarnessError::new(format!("{}: {e}", p.display())))
}
fn parse<T: serde::de::DeserializeOwned>(p: &Path) -> Result<T> {
    serde_json::from_str(&read(p)?).map_err(|e| HarnessError::new(format!("{}: {e}", p.display())))
}
fn write(p: &Path, v: &Value) -> Result<()> {
    util::atomic_write(p, &v.to_string(), 0o600)
}
fn hash(v: &Value) -> String {
    format!("{:x}", Sha256::digest(v.to_string()))
}
fn name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
fn meaningful(s: &str) -> bool {
    let k = s
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>();
    k.chars().count() >= 4
        && !matches!(
            k.as_str(),
            "todo"
                | "none"
                | "unknown"
                | "placeholder"
                | "testspass"
                | "testpassed"
                | "workscorrectly"
                | "fixit"
                | "asexpected"
                | "系统存在问题"
                | "问题得到解决"
                | "已经调查需要修复"
                | "测试通过"
                | "验证通过"
                | "正常工作"
                | "问题已解决"
                | "重试成功"
                | "待补充"
        )
}
fn checklist(text: &str, prefix: &str, todos: &mut Fields) {
    for (n, line) in text.lines().enumerate() {
        if let Some(item) = ["- [ ]", "* [ ]", "TODO:", "TODO："]
            .iter()
            .find_map(|m| line.trim().strip_prefix(m))
        {
            todos.insert(format!("{prefix}.{}", n + 1), item.trim().into());
        }
    }
}
fn manifest(root: &Path, b: &Batch, investigated: bool, todos: &Fields) -> Result<Manifest> {
    if b.issues.is_empty() {
        bail!("empty issue batch");
    }
    let mut ids = BTreeSet::new();
    let mut covered = BTreeSet::new();
    let mut items = Vec::new();
    for d in &b.issues {
        if !name(&d.id)
            || !ids.insert(&d.id)
            || !meaningful(&d.title)
            || d.title.contains(['\r', '\n'])
        {
            bail!("invalid or duplicate id or missing title: {}", d.id);
        }
        let keys = forms::required(root, &d.kind, investigated).map_err(HarnessError::new)?;
        for key in &keys {
            if !d.fields.get(key).is_some_and(|s| meaningful(s)) {
                bail!(
                    "{}: missing or vague {key}; provide concrete observations or checks",
                    d.id
                );
            }
        }
        if investigated && d.covers.is_empty() {
            bail!("{}: map to original TODOs: {:?}", d.id, todos.keys());
        }
        for id in &d.covers {
            if !todos.contains_key(id) {
                bail!("unknown source {id}; available: {:?}", todos.keys());
            }
            covered.insert(id);
        }
        let distinct = keys
            .iter()
            .map(|k| d.fields[k].trim())
            .collect::<BTreeSet<_>>();
        if distinct.len() < 3 {
            bail!(
                "{}: repeated filler does not explain the observation and expected outcome",
                d.id
            );
        }
        let mut body = format!("**{}**\n", d.kind);
        for key in keys
            .iter()
            .chain(d.fields.keys().filter(|k| !keys.contains(k)))
        {
            if !name(key) {
                bail!("invalid field {key}");
            }
            let value = d.fields[key].trim();
            if !value.is_empty() {
                body.push_str(&format!("\n### {key}\n\n{value}\n"));
            }
        }
        let mut sensitive = Vec::new();
        crate::sensitive::scan_text("title", &d.title, &mut sensitive);
        crate::sensitive::scan_text("body", &body, &mut sensitive);
        if !sensitive.is_empty() {
            bail!("{}: redact sensitive material before drafting", d.id);
        }
        items.push((d.id.clone(), d.title.clone(), body));
    }
    if investigated {
        let missing = todos
            .keys()
            .filter(|k| !covered.contains(*k))
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            bail!("unmapped TODOs: {missing:?}");
        }
    }
    Ok(items)
}
fn report_ok(r: &Report, digest: &str, items: &[Draft]) -> bool {
    r.accept
        && r.digest == digest
        && r.findings.len() == items.len()
        && items.iter().all(|draft| {
            r.findings.get(&draft.id).is_some_and(|s| {
                let words = s
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
                    .map(|word| word.trim_matches('.'))
                    .collect::<BTreeSet<_>>();
                let reason = draft
                    .covers
                    .iter()
                    .fold(s.clone(), |text, id| text.replace(id, " "));
                meaningful(&reason) && draft.covers.iter().all(|id| words.contains(id.as_str()))
            })
        })
}
fn session(project: &crate::paths::Project) -> Result<String> {
    let mut id = tasks::current_session();
    if id.is_empty() {
        id = std::env::var("CODEX_THREAD_ID")
            .ok()
            .map(|s| tasks::normalize_session(&s))
            .or_else(|| auth::noted_session().map(|s| s.1))
            .unwrap_or_default();
    }
    if id.is_empty() || crate::hooks::session_identity(project, &id).0.is_empty() {
        bail!("investigated issues require a host session for independent review");
    }
    Ok(id)
}
// Keep even unsuccessful attempts: the next draft must correct the omission,
// rather than shrinking the set against which coverage is measured.
fn retain_sources(path: &Path, current: &BTreeSet<String>) -> Result<()> {
    if path
        .try_exists()
        .map_err(|e| HarnessError::new(e.to_string()))?
    {
        let previous: BTreeSet<String> = parse(path)?;
        let lost = previous.difference(current).collect::<Vec<_>>();
        if !lost.is_empty() {
            bail!("restore missing investigation sources or TODOs: {lost:?}");
        }
        if previous == *current {
            return Ok(());
        }
    }
    write(path, &json!(current))
}

pub(crate) fn run(args: &Args) -> Result<i32> {
    let project = commands::adopted_project()?;
    let root = &project.root;
    if args.path == "issue generate" {
        forms::generate(root, args.flag("check")).map_err(HarnessError::new)?;
        return Ok(0);
    }
    forms::generate(root, true).map_err(HarnessError::new)?;
    let task = tasks::resolve(args.opt("task"))?;
    if !tasks::in_checkout(&task, root) {
        bail!("issue task {} belongs to another checkout", task.id);
    }
    let batch: Batch = parse(Path::new(&args.first("")))?;
    if !name(&batch.id) {
        bail!("use letters, digits, - or _ for the batch id");
    }
    let dir = tasks::task_dir(&task.id).join("issues").join(&batch.id);
    fs::create_dir_all(&dir).map_err(|e| HarnessError::new(e.to_string()))?;
    // A new batch name must not let another session discard a known source.
    let prior = tasks::task_dir(&task.id).join("issue-investigation");
    let _lock = util::locked(&prior, util::LOCK_TIMEOUT)?;
    let originals = read(&handoff::path_for(&task))?;
    let mut records = BTreeMap::new();
    for row in evidence::entries(&project, 0, &task.id) {
        let id = row["id"]
            .as_str()
            .ok_or_else(|| HarnessError::new("missing evidence id"))?;
        let meta = evidence::load_intact(&project, id)?;
        if meta.task != task.id || meta.id != id {
            bail!("evidence {id} does not belong to {}", task.id);
        }
        records.insert(id.to_owned(), meta);
    }
    let messages = inbox::messages(&project)
        .into_iter()
        .filter(|m| m.task == task.id || task.origin.contains(&m.id))
        .map(|m| m.text)
        .collect::<Vec<_>>();
    let mut todos: Fields = task
        .dod
        .iter()
        .map(|d| (d.id.clone(), d.text.clone()))
        .collect();
    let base = todos.len();
    let mut sources = Fields::new();
    for (n, path) in batch.sources.iter().enumerate() {
        let text = read(&root.join(path))?;
        if text.trim().is_empty() {
            bail!("empty investigation source: {path}");
        }
        checklist(&text, &format!("S{}", n + 1), &mut todos);
        sources.insert(path.clone(), text);
    }
    let notes = originals
        .split_once(handoff::META_END)
        .map_or(originals.as_str(), |(_, s)| s);
    checklist(notes, "H", &mut todos);
    for (n, message) in messages.iter().enumerate() {
        checklist(message, &format!("M{}", n + 1), &mut todos);
    }
    let context = format!(
        "{} {} {} {}",
        task.title,
        task.goal,
        notes,
        messages.join(" ")
    )
    .to_lowercase();
    let investigated = batch.investigated
        || prior.exists()
        || !sources.is_empty()
        || !records.is_empty()
        || batch.issues.len() > 1
        || batch
            .issues
            .iter()
            .any(|d| d.fields.contains_key("findings") || !d.covers.is_empty())
        || todos.len() > base
        || base > 1
        || task.dod.iter().any(|d| !d.evidence.is_empty())
        || notes
            .split_once(handoff::LOG_HEADING)
            .is_some_and(|(_, s)| s.lines().filter(|l| l.starts_with("- ")).count() > 1)
        || [
            "拆单",
            "调查结果",
            "调查结论",
            "调查报告",
            "investigation findings",
            "split into issues",
            "findings:",
        ]
        .iter()
        .any(|s| context.contains(s));
    if investigated {
        let mut inventory = BTreeSet::new();
        for (i, path) in batch.sources.iter().enumerate() {
            inventory.insert(format!("S{} {path}", i + 1));
        }
        inventory.extend(todos.keys().cloned());
        inventory.extend(records.keys().cloned());
        retain_sources(&prior, &inventory)?;
        if todos.is_empty() {
            bail!("add original acceptance items or a source with unchecked TODOs");
        }
    }
    let items = manifest(root, &batch, investigated, &todos)?;
    let packet = json!({
        "batch": batch, "task": task.id, "handoff": originals,
        "messages": messages, "sources": sources, "todos": todos,
        "evidence": records, "investigated": investigated, "manifest": items,
        "rules": read(&root.join(".harness/issue-rules.json"))?
    });
    let digest = hash(&packet);
    publish::validate(&batch.repo, &digest, &items).map_err(HarnessError::new)?;
    let snapshot = dir.join("packet.json");
    let receipt = dir.join("review.json");
    if args.path == "issue draft" {
        let author = if investigated {
            session(&project)?
        } else {
            tasks::current_session()
        };
        if receipt.exists() {
            fs::remove_file(&receipt).map_err(|e| HarnessError::new(e.to_string()))?;
        }
        write(
            &snapshot,
            &json!({"digest":digest,"author":author,"packet":packet}),
        )?;
        commands::say(&format!(
            "{} issues, investigated={investigated}, digest {digest}\nPrivate packet: {}",
            items.len(),
            snapshot.display()
        ));
        return Ok(0);
    }
    let saved: Value = parse(&snapshot)?;
    if saved["digest"] != digest || saved["packet"] != packet {
        bail!("draft or source changed; run harness issue draft again");
    }
    if args.path == "issue review" {
        if !investigated {
            bail!("first discovery needs no independent review");
        }
        let reviewer = session(&project)?;
        if saved["author"] == reviewer {
            bail!("review from a separate agent session");
        }
        if args.opt("report").is_empty() {
            bail!("supply --report with a verdict for each draft");
        }
        let report: Report = parse(Path::new(args.opt("report")))?;
        if report.digest != digest {
            bail!("report does not match this packet");
        }
        let accepted = report_ok(&report, &digest, &batch.issues);
        write(&receipt, &json!({"reviewer":reviewer,"report":report}))?;
        if !accepted {
            bail!("review rejected or missing per-draft reasons citing all covered TODO ids");
        }
        return Ok(0);
    }
    if investigated {
        if !receipt.exists() {
            bail!("independent review missing: run harness issue review in another registered session");
        }
        let review: Value = parse(&receipt)?;
        let report: Report = serde_json::from_value(review["report"].clone())
            .map_err(|e| HarnessError::new(e.to_string()))?;
        if review["reviewer"] == saved["author"]
            || review["reviewer"].as_str().unwrap_or("").is_empty()
            || !report_ok(&report, &digest, &batch.issues)
        {
            bail!("independent review required for this version");
        }
    }
    let what = format!(
        "Publish {} GitHub issues to {}. Review packet {} ({digest})",
        items.len(),
        batch.repo,
        snapshot.display()
    );
    let (request, state) = auth::file_request(
        Some(&project),
        "publish",
        &format!("issues:{}#{digest}", batch.repo),
        &what,
        "",
        "",
        "declared",
        &task.id,
        &tasks::current_session(),
        "",
        "",
        "",
    )?;
    let exit = auth::exit_code(&state);
    if exit != 0 {
        commands::say(&format!("Publication {state}: {}", request["id"]));
        return Ok(exit);
    }
    publish::publish(&dir, &batch.repo, &digest, &items).map_err(HarnessError::new)?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn example() -> Batch {
        let guide = include_str!("../../../docs/issues.md");
        serde_json::from_str(
            guide
                .split("```json")
                .nth(1)
                .unwrap()
                .split("```")
                .next()
                .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn a_mapping_does_not_substitute_for_a_verifiable_outcome() {
        let home = Home::new("issue-check");
        let root = home.dir.path();
        let mut todos = Fields::from([("D1".into(), "retry the same order".into())]);
        checklist("- [ ] no duplicate debit\n- [x] old", "S1", &mut todos);
        let mut b = example();
        assert_eq!(manifest(root, &b, true, &todos).unwrap().len(), 1);
        for bad in [
            "",
            "TODO",
            "测试通过。",
            "重试成功",
            "Tests pass!",
            "问题得到解决",
        ] {
            b.issues[0].fields.insert("acceptance".into(), bad.into());
            assert!(manifest(root, &b, true, &todos)
                .unwrap_err()
                .message
                .contains("acceptance"));
        }
        b.issues[0].fields.clear();
        assert!(manifest(root, &b, false, &todos).is_err());
    }
    #[test]
    fn review_must_explain_each_issue_against_the_right_originals() {
        let _home = Home::new("issue-report");
        let b = example();
        let mut r = Report {
            digest: "version".into(),
            accept: true,
            findings: Fields::from([("debit".into(), "D1 and S1.10 require one debit".into())]),
        };
        assert!(!report_ok(&r, "version", &b.issues));
        r.findings.insert("debit".into(), "D1 S1.1".into());
        assert!(!report_ok(&r, "version", &b.issues));
        r.findings
            .insert("debit".into(), "D1 and S1.1 require one debit".into());
        assert!(report_ok(&r, "version", &b.issues));
        assert!(!report_ok(&r, "changed", &b.issues));
        r.accept = false;
        assert!(!report_ok(&r, "version", &b.issues));
    }
}
