//! Pin the original material, never the text generated from it.
use super::*;
use crate::{asks, handoff, inbox};
use std::fs;

pub(super) fn project(task: &Task) -> String {
    if task.root.is_empty() {
        return String::new();
    }
    paths::Project::new(PathBuf::from(&task.root)).id()
}

pub(super) struct Inputs {
    messages: Vec<inbox::Message>,
    approvals: Vec<Value>,
    evidence: BTreeMap<String, Vec<Value>>,
}
#[derive(Default)]
pub(super) struct Snapshot {
    pub versions: Versions,
    pub boundaries: Versions,
    pub rows: Vec<Value>,
}

impl Inputs {
    pub fn new() -> Result<Self> {
        let mut evidence: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        let dir = paths::home().join("evidence");
        if dir.is_dir() {
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                if !entry.file_type()?.is_dir() {
                    continue;
                }
                for row in util::read_jsonl(&entry.path().join("index.jsonl")) {
                    if let Some(id) = row["task"].as_str() {
                        evidence.entry(id.to_owned()).or_default().push(row);
                    }
                }
            }
        }
        Ok(Self {
            messages: inbox::replay(&paths::inbox_file()),
            approvals: crate::auth::unanswered(None)?,
            evidence,
        })
    }

    pub fn approvals(&self, id: &str) -> Vec<&Value> {
        self.approvals.iter().filter(|a| a["task"] == id).collect()
    }

    pub fn inspect(&self, tasks: &[Task]) -> Result<Snapshot> {
        let mut out = Snapshot::default();
        for t in tasks {
            let messages = self
                .messages
                .iter()
                .filter(|m| m.task == t.id || t.origin.contains(&m.id))
                .cloned()
                .collect::<Vec<_>>();
            let approvals = self.approvals(&t.id);
            let asks = asks::load(&t.id)?;
            let evidence = self
                .evidence
                .get(&t.id)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let handoff = match fs::read_to_string(handoff::path_for(t)) {
                Ok(s) => s,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(e.into()),
            };
            let written = handoff
                .split_once(handoff::META_END)
                .map_or(handoff.as_str(), |(_, tail)| tail);
            // A pause changes state and machine-rendered metadata, but no human commitment.
            let mut boundary = json!(t);
            for key in ["state", "updated", "started", "history", "session"] {
                boundary.as_object_mut().unwrap().remove(key);
            }
            let project = project(t);
            let boundary = fingerprint(&json!([
                boundary, project, written, messages, approvals, asks, evidence
            ]));
            let version = fingerprint(&json!([t, boundary]));
            out.versions.insert(t.id.clone(), version.clone());
            out.boundaries.insert(t.id.clone(), boundary);
            let said = messages
                .into_iter()
                .filter_map(inbox::of_human)
                .collect::<Vec<_>>();
            let corrections = crate::correction::reminder(&said, &t.id);
            let holds = said
                .iter()
                .filter(|m| matches!(m.kind.as_str(), "decision" | "feedback"))
                .map(|m| json!({"id":m.id,"at":m.at,"text":m.text}))
                .collect::<Vec<_>>();
            let open = asks
                .iter()
                .filter(|a| matches!(a.status.as_str(), asks::ASKED | asks::DRAFT))
                .collect::<Vec<_>>();
            let mut row = json!({"id":t.id,"project":project,"root":t.root,"version":version,"title":t.title,
                "goal":t.goal,"state":t.state,"branch":t.branch,"base":t.base,"deadline":t.deadline,
                "origin":t.origin,"source":t.from_session,"parent":t.parent,"needs":t.needs,
                "correction":corrections,"constraints":holds,"hold":t.hold,"blocked":t.blocked,
                "dod":t.dod,"asks":open,"approvals":approvals.iter().map(|a|&a["id"]).collect::<Vec<_>>(),
                "evidence":evidence.iter().rev().take(8).map(|a|json!({"id":a["id"],"head":a["head"],"exit":a["exit_code"]})).collect::<Vec<_>>(),
                "next":handoff::section_excerpt_text(written,handoff::NEXT_STEPS),"summary":t.summary,
                "recent":written.lines().rev().filter(|line|!line.trim().is_empty()).take(5).map(|line|util::one_line(line,240)).collect::<Vec<_>>()});
            redact(&mut row);
            out.rows.push(row);
        }
        Ok(out)
    }
    pub fn current(&self, op: &Operation) -> bool {
        members(&op.tasks)
            .and_then(|tasks| self.inspect(&tasks))
            .is_ok_and(|s| s.boundaries == op.boundaries)
    }
}

fn redact(row: &mut Value) {
    match row {
        Value::String(s) => *s = clean(s),
        Value::Array(items) => items.iter_mut().for_each(redact),
        Value::Object(obj) => obj.values_mut().for_each(redact),
        _ => {}
    }
}

// General recall deliberately uses reviewed, non-project wording. A model selects the method,
// but cannot smuggle a customer's name, a prompt or a repository path into another project.
pub(super) const METHODS: &[(&str, &str)] = &[
    (
        "independent-acceptance",
        "Check each original acceptance condition independently, even for shared work.",
    ),
    (
        "replay",
        "Replay a failing example and its control against the same revision.",
    ),
    (
        "rollback",
        "Identify and exercise a recovery path before a destructive change.",
    ),
    (
        "fresh-evidence",
        "Recheck the exact version, environment and scope of the evidence.",
    ),
    (
        "later-correction",
        "Look for later corrections before acting on an earlier request.",
    ),
    (
        "idempotency",
        "Exercise retries and concurrent starts against one durable operation identifier.",
    ),
];

pub(super) fn learn(op: &mut Operation, r: &Value, tasks: &[Task], inputs: &Inputs) -> Result<()> {
    let scope = field(r, "scope")?;
    op.scope = scope.to_owned();
    match scope {
        "task" if tasks.len() == 1 => op.text = clean(field(r, "text")?),
        "project"
            if !op.project.is_empty()
                && tasks.iter().all(|t| {
                    project(t) == op.project
                        && paths::place(Path::new(&t.root))
                            == paths::place(Path::new(&tasks[0].root))
                }) =>
        {
            op.text = clean(field(r, "text")?)
        }
        "general" => {
            let method = field(r, "method")?;
            let mut events = BTreeSet::new();
            let mut projects = BTreeSet::new();
            for t in tasks {
                let mut sources = BTreeSet::new();
                if let Some(s) = &t.from_session {
                    sources.insert(format!("session:{}", s.id));
                }
                for m in &inputs.messages {
                    let of_task = t.origin.contains(&m.id) || m.task == t.id;
                    if of_task && inbox::human_words(m).is_some() {
                        if !m.session.is_empty() {
                            sources.insert(format!("session:{}", m.session));
                        }
                        sources.insert(format!("msg:{}", fingerprint(&json!(m.text.trim()))));
                    }
                }
                if sources.is_empty() || !events.is_disjoint(&sources) {
                    bail!("independent original events required")
                }
                events.extend(sources);
                projects.insert(project(t));
            }
            if projects.len() < 2 || projects.contains("") {
                bail!("general learning needs independent projects")
            }
            op.text = METHODS
                .iter()
                .find(|(name, _)| *name == method)
                .ok_or_else(|| HarnessError::new("unknown general method"))?
                .1
                .into();
        }
        _ => bail!("scope does not match the source tasks"),
    }
    Ok(())
}

// The budget is for generated prose only. Structured obligations and corrections have priority.
pub(super) fn recall(l: &Ledger, inputs: &Inputs, t: &Task, budget: usize) -> Vec<String> {
    let Ok(withdrawn) = metrics::quarantined() else {
        return vec![];
    };
    let mut left = budget;
    let mut lines = vec![];
    let mut seen = BTreeSet::new();
    for op in l
        .operations
        .iter()
        .rev()
        .filter(|op| op.active && matches!(op.kind.as_str(), "compact" | "learn"))
    {
        let applies = match op.scope.as_str() {
            "task" => op.tasks.contains(&t.id),
            "project" => {
                project(t) == op.project
                    && members(&op.tasks).is_ok_and(|ts| {
                        ts.iter().all(|s| {
                            paths::place(Path::new(&s.root)) == paths::place(Path::new(&t.root))
                        })
                    })
            }
            "general" => true,
            _ => false,
        };
        if !applies || withdrawn.contains(&op.id) || !inputs.current(op) || !seen.insert(&op.text) {
            continue;
        }
        let excerpt = util::one_line(&op.text, left);
        lines.push(format!(
            "{} {} (context only, {}): {excerpt}",
            op.kind, op.scope, op.id
        ));
        left = left.saturating_sub(excerpt.chars().count());
        if left < 32 || lines.len() >= 4 {
            break;
        }
    }
    lines
}

pub(crate) fn brief(t: &Task, limit: usize) -> Vec<String> {
    if !enabled() {
        return vec![];
    }
    let Ok(l) = read() else {
        return vec!["Governance unavailable; check the original tasks.".into()];
    };
    let mut lines = vec![];
    for op in l
        .operations
        .iter()
        .filter(|op| op.active && op.tasks.contains(&t.id))
    {
        match op.kind.as_str() {
            "deferred" => lines.push(dispatch::coordination(op)),
            "merge" | "related" => {
                let reason = if project(t) == op.project {
                    util::one_line(&op.reason, 140)
                } else {
                    String::new()
                };
                lines.push(format!("{} {}: {}. {reason} Separate acceptance, evidence and authorization for each original task.",op.kind,op.id,op.tasks.join(", ")));
                if let Ok(group) = members(&op.tasks) {
                    for other in group.iter().filter(|other| {
                        other.id != t.id
                            && active(other)
                            && project(other) == project(t)
                            && paths::place(Path::new(&other.root))
                                == paths::place(Path::new(&t.root))
                    }) {
                        lines.push(format!(
                            "{} [{}] due {}: {}. Needs: {}",
                            other.id,
                            other.state,
                            other.deadline.as_deref().unwrap_or("-"),
                            clean(&crate::brief::acceptance_line(other, 5)),
                            other.needs.join(",")
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    if !l.paused
        && l.operations
            .iter()
            .any(|op| op.active && matches!(op.kind.as_str(), "learn" | "compact"))
    {
        if let Ok(inputs) = Inputs::new() {
            let cost = if t.blocked.is_some() || t.dod.len() > 3 {
                3
            } else {
                6
            };
            lines.extend(recall(&l, &inputs, t, (limit / cost).clamp(80, 1600)));
        }
    }
    lines
}
