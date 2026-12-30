//! Record external delivery separately from a locally verified close. No check runs, GitHub
//! writes, or agent messages. Missing, ambiguous or stale evidence leaves the task alone.
use crate::{
    asks, auth,
    paths::Project,
    tasks::{self, Task},
    util::{self, Result},
};
use regex::Regex;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

fn pair(task: &Task) -> Option<(u64, u64)> {
    if task.state != "active"
        || task.blocked.is_some()
        || task.closed.is_some()
        || task.rest.contains_key("github_delivery")
        || task.result.is_some()
        || task.parent.is_some()
        || !task.forks.is_empty()
        || !task.expected.is_empty()
        || !task.workspace.is_empty()
        || task.baselines.len() != 1
        || !task.baselines[0].path.is_empty()
        || task.branch.is_empty()
        || task.branch == "HEAD"
        || task.dod.is_empty()
        || !task.id.starts_with("T-")
        || task.id.contains(['/', '\\'])
        || task.dod.iter().any(|d| {
            d.status != "attested"
                || d.evidence.trim().is_empty()
                || !d.check.is_empty()
                || !d.signer.is_empty()
                || d.review.is_some()
        })
    {
        return None;
    }
    let pattern = Regex::new(r"(?i)^Issue\s+#([1-9]\d*)\b[^#]*\(PR\s+#([1-9]\d*)\)$").ok()?;
    let m = pattern.captures(task.title.trim())?;
    Some((m[1].parse().ok()?, m[2].parse().ok()?))
}

fn origin(url: &str) -> Option<String> {
    let slug = url
        .strip_prefix("git@github.com:")
        .or_else(|| url.strip_prefix("https://github.com/"))
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))?
        .trim_end_matches('/');
    let slug = slug.strip_suffix(".git").unwrap_or(slug);
    Regex::new(r"^[a-zA-Z0-9][a-zA-Z0-9-]*/[a-zA-Z0-9_][a-zA-Z0-9_.-]*$")
        .ok()?
        .is_match(slug)
        .then(|| slug.to_owned())
}

fn view(repo: &str, kind: &str, number: u64, fields: &str) -> Option<Value> {
    view_within(repo, kind, number, fields, Duration::from_secs(20))
}

fn view_within(
    repo: &str,
    kind: &str,
    number: u64,
    fields: &str,
    budget: Duration,
) -> Option<Value> {
    let home = std::env::var_os("HOME")?;
    let local = Path::new(&home).join(".local/bin/gh");
    let gh = [
        local.as_path(),
        Path::new("/opt/homebrew/bin/gh"),
        Path::new("/usr/local/bin/gh"),
        Path::new("/usr/bin/gh"),
    ]
    .into_iter()
    .find(|p| p.is_file())?
    .to_str()?;
    let mut argv = util::strings(&[
        gh,
        kind,
        "view",
        &number.to_string(),
        "--repo",
        &format!("github.com/{repo}"),
        "--json",
        fields,
    ]);
    if kind == "pr" && fields.split(',').any(|f| f == "commits") {
        argv.extend(util::strings(&["--jq", ".commits |= map(.oid)"]));
    }
    let (code, out, _) = util::capture(
        &argv,
        Path::new("/"),
        budget,
        &[
            ("GH_PROMPT_DISABLED".into(), "1".into()),
            ("GH_NO_UPDATE_NOTIFIER".into(), "1".into()),
        ],
    );
    if code != 0 {
        return None;
    }
    serde_json::from_str(&out).ok()
}

fn oid(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

/// A stored, explicit GitHub PR command is the only source of an external target.
/// Never infer it from a title, the current checkout, or today's branch.
pub(crate) fn merge_target(request: &Value) -> Option<(String, u64, Option<String>)> {
    if request["scenario"] != "shared-change"
        || request["rule"] != "shared-change.pull-request-merge"
    {
        return None;
    }
    let scope = request["scope"]
        .as_str()?
        .strip_prefix("pull-request-merge:")?;
    let command = request["command"].as_str()?;
    if auth::fingerprint(command) != request["fingerprint"] || command.contains("GH_HOST") {
        return None;
    }
    let segments = auth::read(command, "");
    // Typical capture wrappers keep just the last few output lines and report
    // the status. No second operation can be covered by this observation.
    let mut actions = segments.iter().filter(|s| {
        if !s.remote.is_empty() || !s.redirects.is_empty() {
            return true;
        }
        match (s.name(), s.args()) {
            ("cd", [_]) => false,
            ("tail", [n])
                if n.strip_prefix('-')
                    .and_then(|v| v.parse::<u32>().ok())
                    .is_some() =>
            {
                false
            }
            ("echo", [status]) if status == "rc=$?" => false,
            _ => true,
        }
    });
    let gh = actions.next()?;
    if actions.next().is_some() || gh.name() != "gh" || !gh.remote.is_empty() || !gh.env.is_empty()
    {
        return None;
    }
    let mut args = gh.args().iter().map(String::as_str);
    if args.next()? != "pr" || args.next()? != "merge" {
        return None;
    }
    let (mut repo, mut number, mut head) = (None, None, None);
    while let Some(word) = args.next() {
        match word {
            "--repo" | "-R" if repo.is_none() => repo = args.next(),
            "--match-head-commit" if head.is_none() => head = args.next(),
            "--merge" | "-m" | "--squash" | "-s" | "--rebase" | "-r" | "--auto" | "--admin" => (),
            _ if word.starts_with("--repo=") && repo.is_none() => {
                repo = word.strip_prefix("--repo=")
            }
            _ if word.starts_with("--match-head-commit=") && head.is_none() => {
                head = word.strip_prefix("--match-head-commit=")
            }
            _ if number.is_none() && word.bytes().all(|b| b.is_ascii_digit()) => {
                number = word.parse::<u64>().ok()
            }
            _ => return None,
        }
    }
    let repo = repo?;
    if !repo.eq_ignore_ascii_case(scope)
        || origin(&format!("https://github.com/{repo}")).as_deref() != Some(repo)
        || head.is_some_and(|s| !oid(s))
    {
        return None;
    }
    Some((
        scope.to_owned(),
        number.filter(|n| *n > 0)?,
        head.map(str::to_owned),
    ))
}

pub(crate) enum MergeObservation {
    Open,
    Obsolete(String),
}

/// Only a matching response can make a question obsolete. Keep the external
/// outcome separate from human decisions, even for a successful merge.
pub(crate) fn merge_observation(
    repo: &str,
    number: u64,
    expected: Option<&str>,
    budget: Duration,
) -> Option<MergeObservation> {
    let pr = view_within(
        repo,
        "pr",
        number,
        "number,url,state,headRefOid,mergedAt,mergeCommit,closedAt",
        budget,
    )?;
    let url = format!("https://github.com/{repo}/pull/{number}");
    let head = pr["headRefOid"].as_str()?;
    if pr["number"] != number || !pr["url"].as_str()?.eq_ignore_ascii_case(&url) || !oid(head) {
        return None;
    }
    let outcome = match pr["state"].as_str()? {
        "MERGED" => {
            let at = pr["mergedAt"].as_str()?;
            util::parse_iso(at).ok()?;
            let commit = pr["mergeCommit"]["oid"].as_str().filter(|s| oid(s))?;
            format!("merged at {at} ({commit})")
        }
        "CLOSED" if pr.get("mergedAt")?.is_null() && pr["mergeCommit"].is_null() => {
            let at = pr["closedAt"].as_str()?;
            util::parse_iso(at).ok()?;
            format!("closed without merge at {at}")
        }
        "OPEN"
            if pr.get("mergedAt")?.is_null()
                && pr.get("closedAt")?.is_null()
                && pr["mergeCommit"].is_null() =>
        {
            "open".to_owned()
        }
        _ => return None,
    };
    if let Some(wanted) = expected.filter(|s| !s.eq_ignore_ascii_case(head)) {
        return Some(MergeObservation::Obsolete(format!(
            "{url}: target changed from {wanted} to {head}; {outcome}"
        )));
    }
    if outcome == "open" {
        return Some(MergeObservation::Open);
    }
    Some(MergeObservation::Obsolete(format!(
        "{url}: {outcome}; head {head}"
    )))
}

fn verified(issue: &Value, pr: &Value, url: &str, branch: &str, head: &str) -> bool {
    issue["state"] == "CLOSED"
        && issue["stateReason"] == "COMPLETED"
        && issue["url"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(url))
        && pr["state"] == "MERGED"
        && pr["mergedAt"].is_string()
        && pr["isCrossRepository"] == false
        && pr["mergeCommit"]["oid"].as_str().is_some_and(oid)
        && pr["headRefName"] == branch
        && oid(head)
        && (pr["headRefOid"] == head
            || pr["commits"]
                .as_array()
                .is_some_and(|v| v.iter().any(|s| s == head)))
        && pr["closingIssuesReferences"].as_array().is_some_and(|v| {
            v.iter().any(|r| {
                r["url"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(url))
            })
        })
}

fn receipt(task: &Task, (issue, pr): (u64, u64)) -> Option<Value> {
    let root = Path::new(&task.root);
    let (code, remote, _) = util::git(
        root,
        &[
            "config",
            "--local",
            "--no-includes",
            "--get",
            "remote.origin.url",
        ],
    );
    if code != 0 {
        return None;
    }
    let repo = origin(&remote)?;
    let p = view(
        &repo,
        "pr",
        pr,
        concat!(
            "number,state,mergedAt,headRefName,headRefOid,isCrossRepository,",
            "mergeCommit,closingIssuesReferences,commits"
        ),
    )?;
    if p["number"] != pr || p["state"] != "MERGED" {
        return None;
    }
    let i = view(
        &repo,
        "issue",
        issue,
        "number,url,state,stateReason,closedAt",
    )?;
    let url = format!("https://github.com/{repo}/issues/{issue}");
    let (code, status, _) = util::git(
        root,
        &[
            "-c",
            "core.fsmonitor=false",
            "status",
            "--porcelain=v2",
            "--branch",
            "--no-ahead-behind",
            "--untracked-files=normal",
            "--ignore-submodules=none",
        ],
    );
    let head = status.lines().next()?.strip_prefix("# branch.oid ")?;
    if code != 0
        || !status.lines().all(|s| s.starts_with("# branch."))
        || !status
            .lines()
            .any(|s| s.strip_prefix("# branch.head ") == Some(&task.branch))
        || head == task.base
        || !task.dod.iter().all(|d| {
            d.head
                .as_ref()
                .is_some_and(|h| h.len() >= 12 && head.starts_with(h))
        })
        || i["number"] != issue
        || !verified(&i, &p, &url, &task.branch, head)
        || asks::load(&task.id)
            .ok()?
            .iter()
            .any(|a| matches!(a.status.as_str(), asks::DRAFT | asks::ASKED))
        || auth::unanswered_for(Some(&Project::new(root)))
            .ok()?
            .iter()
            .any(|r| r["task"] == task.id)
    {
        return None;
    }
    Some(
        json!({"issue":url,"pr":format!("https://github.com/{repo}/pull/{pr}"),"merged_at":p["mergedAt"],
        "closed_at":i["closedAt"],"merge":p["mergeCommit"]["oid"],"pr_head":p["headRefOid"],"local_head":head}),
    )
}

pub(crate) fn sync(id: &str) -> Result<Value> {
    let mut integrated = Vec::new();
    let mut skipped = Vec::new();
    let candidates = if id.is_empty() {
        tasks::all_tasks()?
    } else {
        vec![tasks::resolve(id)?]
    };
    for mut task in candidates {
        if !id.is_empty() && task.id != id {
            continue;
        }
        let Some(numbers) = pair(&task) else { continue };
        let Some(data) = receipt(&task, numbers) else {
            skipped.push(task.id);
            continue;
        };
        let summary = format!(
            "GitHub: {} closed, PR #{} merged ({}). Local acceptance not certified.",
            data["issue"].as_str().unwrap_or_default(),
            numbers.1,
            &data["merge"].as_str().unwrap()[..12]
        );
        task.summary = summary.clone();
        task.rest.insert("github_delivery".into(), data);
        tasks::set_state(&mut task, "integrated", &summary, None)?;
        integrated.push(task.id);
    }
    Ok(json!({"integrated":integrated,"skipped":skipped}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::{Baseline, Item};

    #[test]
    fn only_explicit_pairs_with_evidence_are_candidates() {
        let mut t = Task {
            id: "T-test".into(),
            title: "Issue #13: update docs (PR #25)".into(),
            branch: "fix/docs".into(),
            baselines: vec![Baseline::default()],
            state: "active".into(),
            dod: vec![Item {
                status: "attested".into(),
                evidence: "E-1".into(),
                ..Item::default()
            }],
            ..Task::default()
        };
        assert_eq!(pair(&t), Some((13, 25)));
        for state in ["blocked", "paused", "done", "integrated"] {
            t.state = state.into();
            assert!(pair(&t).is_none());
        }
        t.state = "active".into();
        t.dod[0].status = "open".into();
        assert!(pair(&t).is_none());
        t.dod[0].status = "attested".into();
        for title in [
            "Issue #13 and #15 (PR #25)",
            "Issue #13 (PR #25) follow-up",
            "Fix #13",
        ] {
            t.title = title.into();
            assert!(pair(&t).is_none());
        }
    }

    #[test]
    fn reject_lookalike_origins_and_cross_repo_closures() {
        assert_eq!(
            origin("git@github.com:acme/docs.git").as_deref(),
            Some("acme/docs")
        );
        assert!(origin("https://github.com.example.com/acme/docs").is_none());
        assert!(origin("https://github.com/acme/docs/issues/1").is_none());
        let url = "https://github.com/acme/docs/issues/13";
        let head = "a".repeat(40);
        let issue = json!({"state":"CLOSED","stateReason":"COMPLETED","url":url});
        let pr = json!({"state":"MERGED","mergedAt":"2026-01-01","headRefName":"fix/docs",
            "headRefOid":"b".repeat(40),"mergeCommit":{"oid":"c".repeat(40)},"isCrossRepository":false,
            "commits":[head],"closingIssuesReferences":[{"url":url}]});
        assert!(verified(&issue, &pr, url, "fix/docs", &head));
        assert!(!verified(&issue, &pr, url, "other", &head));
        assert!(!verified(&issue, &pr, url, "fix/docs", &"d".repeat(40)));
        for (key, value) in [
            ("state", json!("CLOSED")),
            ("isCrossRepository", json!(true)),
            (
                "closingIssuesReferences",
                json!([{"url":"https://github.com/other/docs/issues/13"}]),
            ),
        ] {
            let mut wrong = pr.clone();
            wrong[key] = value;
            assert!(!verified(&issue, &wrong, url, "fix/docs", &head));
        }
        for (key, value) in [("state", "OPEN"), ("stateReason", "NOT_PLANNED")] {
            let mut wrong = issue.clone();
            wrong[key] = json!(value);
            assert!(!verified(&wrong, &pr, url, "fix/docs", &head));
        }
    }
}
