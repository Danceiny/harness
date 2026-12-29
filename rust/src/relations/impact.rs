//! Only a scoped assessment can carry impact another hop.
use super::*;
use serde_json::Value;
use std::collections::VecDeque;
#[derive(Default, Serialize, Deserialize, Clone)]
pub(crate) struct Assessment {
    task: String,
    fact: String,
    revision: String,
    outcome: String,
    evidence: String,
    request: String,
    version: String,
    environment: String,
}

pub(super) fn revision(project: &Project) -> Result<String> {
    let (code, patch, _) = util::git_ask(
        &project.root,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "HEAD",
            "--",
            ".",
        ],
    );
    if code != 0 {
        bail!("could not determine the current change");
    }
    Ok(format!(
        "{}-{}",
        util::git_head(&project.root),
        util::digest(&patch, 20)
    ))
}
fn applies(f: &Fact, r: &str) -> bool {
    f.resource == r || f.resource.rsplit(['.', '/', '#']).next() == Some(r)
}
fn walk<'a>(
    rows: &'a [Fact],
    start: &str,
    changes: &BTreeSet<String>,
    decisions: &BTreeMap<&str, &str>,
    v: &str,
    e: &str,
) -> Vec<(&'a Fact, String)> {
    let mut q = VecDeque::from([(start.to_owned(), String::new(), String::new(), e.to_owned())]);
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    while let Some((provider, component, parent, scope)) = q.pop_front() {
        for f in rows
            .iter()
            .filter(|f| f.object == provider && f.dependency())
        {
            if !component.is_empty()
                && !f.target_component.is_empty()
                && component != f.target_component
            {
                continue;
            }
            if !f.matches_scope(if parent.is_empty() { v } else { "" }, &scope) {
                continue;
            }
            if parent.is_empty() && !changes.is_empty() && !changes.iter().any(|r| applies(f, r)) {
                continue;
            }
            if !seen.insert(f.id.clone()) {
                continue;
            }
            out.push((f, parent.clone()));
            if matches!(
                decisions.get(f.id.as_str()).copied(),
                Some("contract" | "runtime" | "propagate")
            ) {
                q.push_back((
                    f.subject.clone(),
                    f.component.clone(),
                    f.id.clone(),
                    f.environment.clone(),
                ));
            }
        }
    }
    out
}
fn decisions<'a>(s: &'a Store, task: &str, rev: &str) -> BTreeMap<&'a str, &'a str> {
    s.assessments
        .iter()
        .filter(|a| a.task == task && a.revision == rev)
        .map(|a| (a.fact.as_str(), a.outcome.as_str()))
        .collect()
}
fn changes(p: &Project, t: &Task) -> BTreeSet<String> {
    discover::changed_contracts(p, t)
        .into_iter()
        .map(|(_, r)| r)
        .collect()
}
pub(crate) fn trace(
    p: &Project,
    task: Option<&Task>,
    resource: &str,
    v: &str,
    e: &str,
) -> Result<Value> {
    let home = paths::home();
    let s = load(&home)?;
    let rows = visible(&home, &s)?;
    let rev = revision(p)?;
    let applied = decisions(&s, task.map_or("", |t| t.id.as_str()), &rev);
    let fields = if !resource.is_empty() {
        BTreeSet::from([resource.to_owned()])
    } else {
        task.map(|t| changes(p, t)).unwrap_or_default()
    };
    let steps:Vec<_>=walk(&rows,&discover::identity(p),&fields,&applied,v,e).into_iter().map(|(f,parent)|json!({
 "relation":f.id,"from":parent,"consumer":f.subject,"component":f.component,"resource":f.resource,
 "version":f.version,"environment":f.environment,"assessment":applied.get(f.id.as_str()).unwrap_or(&"investigate")
 })).collect();
    Ok(
        json!({"revision":rev,"changes":fields,"steps":steps,"coverage":"local authorized observations only"}),
    )
}

pub(crate) fn problems(p: &Project, t: &Task) -> Result<Vec<String>> {
    let home = paths::home();
    let mut gaps = dispatch::pending(&home, &t.id)?;
    let store = load(&home)?;
    let rows = visible(&home, &store)?;
    if !rows
        .iter()
        .any(|f| f.dependency() && !f.resource.is_empty())
    {
        return Ok(gaps);
    }
    let id = discover::identity(p);
    if !rows.iter().any(|f| f.dependency() && f.object == id) {
        return Ok(gaps);
    }
    let fields = changes(p, t);
    if fields.is_empty() {
        return Ok(gaps);
    }
    let rev = revision(p)?;
    let applied = decisions(&store, &t.id, &rev);
    for (f, _) in walk(&rows, &id, &fields, &applied, "", "") {
        // An unresolved package, unknown version or unknown deployment is a lead.
        // It cannot impose an obligation that no scoped check could discharge.
        if f.confidence == "inferred"
            || f.resource.is_empty()
            || f.version.is_empty()
            || f.environment.is_empty()
        {
            continue;
        }
        let verdict = applied.get(f.id.as_str()).copied();
        if matches!(verdict, Some("clear" | "propagate")) {
            continue;
        }
        if matches!(verdict, Some("check" | "contract" | "runtime")) {
            if let Some(a) = store
                .assessments
                .iter()
                .rev()
                .find(|a| a.task == t.id && a.revision == rev && a.fact == f.id)
            {
                let waits = dispatch::command("waits", &json!({"task":t.id}))?;
                if waits.as_array().is_some_and(|list| {
                    list.iter()
                        .any(|w| w["id"] == a.request && w["cancelled"] == false)
                }) {
                    continue;
                }
            }
        }
        gaps.push(format!(
            "Investigate {} before closing: {}. Use `harness relation assess --help`.",
            f.id,
            util::one_line(&f.label(), 180)
        ));
        if gaps.len() >= 8 {
            break;
        }
    }
    Ok(gaps)
}

/// Classification belongs to the working agent. A scope-bound local proof must
/// exist before clearing risk or routing a repair. A question needs no such proof.
pub(crate) fn assess(p: &Project, t: &Task, input: &Value) -> Result<Value> {
    let home = paths::home();
    let store = load(&home)?;
    let rows = visible(&home, &store)?;
    let field = |k: &str| input[k].as_str().unwrap_or("");
    let Some(f) = rows.iter().find(|f| f.id == field("id")) else {
        bail!("unknown or withdrawn observation");
    };
    if !f.dependency() {
        bail!("this is context, not a dependency");
    }
    let rev = revision(p)?;
    let applied = decisions(&store, &t.id, &rev);
    if !walk(
        &rows,
        &discover::identity(p),
        &BTreeSet::new(),
        &applied,
        "",
        "",
    )
    .iter()
    .any(|(e, _)| e.id == f.id)
    {
        bail!("not a consumer of this change; investigate the preceding dependency first");
    }
    let version = field("version");
    let environment = field("environment");
    let outcome = field("outcome");
    let evidence = field("evidence");
    if !matches!(
        outcome,
        "clear" | "propagate" | "check" | "contract" | "runtime" | "unknown"
    ) {
        bail!("unknown assessment");
    }
    if version.is_empty() || environment.is_empty() || !f.matches_scope(version, environment) {
        bail!("record an observation for the target version and environment first");
    }
    if !matches!(outcome, "check" | "unknown") {
        let e = crate::evidence::load_intact(p, evidence)?;
        if e.task != t.id
            || e.head != util::git_head(&p.root)
            || e.head.is_empty()
            || e.exit_code != 0
            || e.timed_out
            || e.pipeline
        {
            bail!("attach an intact successful check for this task and checkout revision");
        }
        for (key, val) in [
            ("relation", f.id.as_str()),
            ("revision", &rev),
            ("version", version),
            ("environment", environment),
            ("outcome", outcome),
        ] {
            if !e.under_test.get(key).is_some_and(|meta| meta.value == val) {
                bail!("scope the check with --on {key}={val} (see relation trace)");
            }
        }
    }
    let mut response = json!({"relation":f.id,"outcome":outcome,"revision":rev});
    let mut request = String::new();
    if matches!(outcome, "contract" | "runtime" | "check") {
        let queued = dispatch::command(
            "request",
            &json!({"project":f.subject,"component":f.component,"kind":outcome,"task":t.id,
     "version":version,"environment":environment,"goal":field("goal"),"step":field("step"),
     "resource":f.resource,"evidence":evidence,"revision":rev,"fact":f.id}),
        )?;
        request = queued["id"].as_str().unwrap_or("").to_owned();
        response["request"] = queued;
    }
    edit(&home, |s| {
        s.assessments.push(Assessment {
            task: t.id.clone(),
            fact: f.id.clone(),
            revision: rev,
            outcome: outcome.to_owned(),
            evidence: evidence.to_owned(),
            request,
            version: version.into(),
            environment: environment.into(),
        });
        Ok(())
    })?;
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follow_only_confirmed_paths_until_containment_even_through_cycles() {
        let edge = |id: &str, provider: &str, consumer: &str| Fact {
            id: id.into(),
            object: provider.into(),
            subject: consumer.into(),
            kind: "api".into(),
            resource: "field".into(),
            environment: "test".into(),
            version: "2".into(),
            ..Fact::default()
        };
        let rows = vec![
            edge("1", "a", "b"),
            edge("2", "b", "c"),
            edge("3", "c", "d"),
            edge("4", "d", "e"),
            edge("5", "e", "a"),
            Fact {
                environment: "prod".into(),
                ..edge("6", "b", "prod-consumer")
            },
            Fact {
                version: "1".into(),
                ..edge("7", "a", "old-consumer")
            },
        ];
        let fields = BTreeSet::from(["field".into()]);
        let mut decisions = BTreeMap::new();
        assert_eq!(walk(&rows, "a", &fields, &decisions, "2", "test").len(), 1);
        decisions.insert("1", "propagate");
        decisions.insert("2", "clear");
        assert_eq!(walk(&rows, "a", &fields, &decisions, "2", "").len(), 2);
        decisions.insert("2", "contract");
        decisions.insert("3", "runtime");
        decisions.insert("4", "propagate");
        decisions.insert("5", "propagate");
        let path = walk(&rows[..6], "a", &fields, &decisions, "2", "");
        assert_eq!(path.len(), 5);
        assert_eq!(path.last().unwrap().1, "4");
        assert!(walk(
            &rows,
            "a",
            &BTreeSet::from(["unrelated".into()]),
            &decisions,
            "2",
            "test"
        )
        .is_empty());
    }
}
