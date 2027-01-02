//! A verifiable missing fact can be useful before the first example.
//! Treat evidence that these declarations need an answer as a veto.
use super::*;

// Only match opening attributes. A custom label cannot tell us the target.
// The literal repository is for comparison and advice, never for granting.
pub(super) fn repository(row: &Value) -> Option<&str> {
    let command = field(row, "command");
    if row["origin"] != "declared"
        || row["scenario"] != "shared-change"
        || row["level"] != "scenario"
        || matches!(field(row, "project"), "" | "-")
        || field(row, "checkout").is_empty()
        || field(row, "task").trim().is_empty()
        || row.get("freeze").is_some()
        || row.get("assistance").is_some()
        || !auth::unpinned_merge(command)
        || !auth::remote_of(row).is_empty()
    {
        return None;
    }
    let (scope, suffix) = field(row, "scope").split_once('#')?;
    let mark = auth::fingerprint(command);
    if scope.is_empty() || row["fingerprint"] != mark || suffix != &mark[..10] {
        return None;
    }
    let mut parts = command.split_ascii_whitespace();
    parts.find(|s| matches!(*s, "--repo" | "-R"))?;
    let repo = parts.next()?;
    if repo
        .split('/')
        .any(|p| p.starts_with('-') || matches!(p, "." | ".."))
        || scope
            .strip_prefix("pull-request-merge:")
            .is_some_and(|target| !target.eq_ignore_ascii_case(repo))
    {
        return None;
    }
    Some(repo)
}

#[derive(Debug, PartialEq)]
enum Evidence {
    Cold,
    Supported,
    Retired,
}

fn evidence(rows: &[Value], project: &Value, repo: &str, at: util::Moment) -> Evidence {
    let mut result = Evidence::Cold;
    for row in rows {
        if &row["project"] != project
            || !repository(row).is_some_and(|s| s.eq_ignore_ascii_case(repo))
        {
            continue;
        }
        let (Ok(opened), Ok(end)) = (
            util::parse_iso(field(row, "created")),
            util::parse_iso(field(first(row), "decided")),
        ) else {
            continue;
        };
        if end < opened || end >= at || at - end > chrono::Duration::days(7) {
            continue;
        }
        if !requester_without_answer_evidence(row) {
            return Evidence::Retired;
        }
        result = Evidence::Supported;
    }
    result
}

// These are structural opportunities, separate from the prediction score.
// Unknown historical review requirements or budgets can reduce live use.
pub(super) fn estimate(rows: &[Value], now: util::Moment) -> Value {
    let (mut cold, mut supported, mut retired, mut answered) = (0, 0, 0, 0);
    let mut withdrawals = Withdrawals::default();
    for row in rows {
        let (Some(repo), Ok(at)) = (repository(row), util::parse_iso(field(row, "created"))) else {
            continue;
        };
        if at > now {
            continue;
        }
        match evidence(rows, &row["project"], repo, at) {
            Evidence::Cold => cold += 1,
            Evidence::Supported => supported += 1,
            Evidence::Retired => {
                retired += 1;
                continue;
            }
        }
        withdrawals.observe(row, at, now, &mut answered);
    }
    json!({"matches":cold+supported,"cold_start":cold,"supported":supported,"retired":retired,
        "later_withdrawn_without_answer_evidence":withdrawals.requester_without_answer_evidence,
        "later_answered":answered,"other":cold+supported-answered-withdrawals.requester_without_answer_evidence})
}

// Called only by the declaration path after policy, pending and grant checks.
pub(crate) fn check_head(
    project: &Project,
    d: &auth::Decision,
    command: &str,
    task: &str,
    exact: &str,
) -> Option<String> {
    if task.is_empty()
        || review_at_filing(project, task) != Review::Standard
        || Rule::CheckCoverage.decide(false, true, false) != "check"
    {
        return None;
    }
    let mark = auth::fingerprint(command);
    let current = json!({"scenario":d.scenario,"scope":exact,"project":auth::project_key(Some(project)),
        "level":d.level,"origin":"declared","checkout":paths::checkout(&project.root),
        "command":command,"task":task,"fingerprint":mark});
    let repo = repository(&current)?;
    let rows = auth::requests(Some(project), &[]).ok()?;
    let now = util::now();
    if rows.iter().any(|row| {
        (row["checkout"] == current["checkout"]
            && row["command"] == command
            && matches!(
                field(row, "state"),
                "approved" | "pending" | "needs-plan" | "denied"
            ))
            || (repository(row).is_some_and(|r| r.eq_ignore_ascii_case(repo))
                && !requester_without_answer_evidence(row)
                && util::parse_iso(field(first(row), "decided"))
                    .is_ok_and(|t| t.timestamp() == now.timestamp()))
    }) {
        return None;
    }
    let why = match evidence(&rows, &current["project"], repo, now) {
        Evidence::Retired => return None,
        Evidence::Cold => "The merge does not pin the reviewed head.",
        Evidence::Supported => {
            "A recent unpinned request here was withdrawn without a recorded answer."
        }
    };
    let pr = command.split_ascii_whitespace().nth(3)?;
    let detail = format!("{why} Check gh pr view {pr} --repo {repo} --json state,headRefOid. Verify the target and reviewed commit. If the merge is still needed, consider a separate request pinned to that full SHA with --match-head-commit. An answer given to an unpinned merge covers no pinned one: they are different questions.");
    offer(
        project,
        check_key(&current, task, &mark),
        "missing_head",
        &detail,
        now,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(day: u32) -> Value {
        let command = format!("gh pr merge {day} --repo org/shop --merge");
        let mark = auth::fingerprint(&command);
        json!({"command":command,"task":"T-a","checkout":"work","origin":"declared","scenario":"shared-change",
            "level":"scenario","project":"a@b","fingerprint":mark,"scope":format!("merge#{}", &mark[..10]),
            "created":format!("2026-12-{day:02}T09:00:00Z"),"decided":format!("2026-12-{day:02}T10:00:00Z"),
            "state":"withdrawn","via":"asker"})
    }

    #[test]
    fn approval_head_check_retires_only_on_visible_local_counterexamples() {
        let _home = crate::testutil::Home::new("head-");
        let mut answered = row(2);
        answered["state"] = json!("approved");
        answered["via"] = json!("chat");
        let at = util::parse_iso(field(&answered, "decided")).unwrap();
        let prior = [answered.clone(), row(1)];
        let source =
            |project: &str, repo: &str, time| evidence(&prior, &json!(project), repo, time);
        assert_eq!(source("a@b", "ORG/shop", at), Evidence::Supported);
        assert_eq!(
            source("a@b", "org/shop", at + chrono::Duration::seconds(1)),
            Evidence::Retired
        );
        assert_eq!(
            source("a@b", "org/shop", at + chrono::Duration::days(8)),
            Evidence::Cold
        );
        assert_eq!(source("a@c", "org/shop", at), Evidence::Cold);
        assert_eq!(source("a@b", "other/shop", at), Evidence::Cold);
        for state in ["denied", "approved"] {
            answered["state"] = json!(state);
            let rows = [row(3), answered.clone(), row(1)];
            assert_eq!(
                estimate(&rows, at + chrono::Duration::days(2)),
                json!({
                "matches":2,"cold_start":1,"supported":1,"retired":1,
                "later_withdrawn_without_answer_evidence":1,"later_answered":1,"other":0})
            );
        }
    }

    #[test]
    fn approval_head_check_excludes_tool_calls_and_ambiguous_targets() {
        let _home = crate::testutil::Home::new("head-target-");
        for (key, value) in [
            ("origin", "tripwire"),
            ("task", ""),
            ("project", "-"),
            ("checkout", ""),
            ("level", "red"),
            ("remote", "other"),
            ("fingerprint", "wrong"),
            ("freeze", "active"),
        ] {
            let mut candidate = row(1);
            candidate[key] = json!(value);
            assert_eq!(repository(&candidate), None, "{key}");
        }
        let mut candidate = row(1);
        let mark = field(&candidate, "fingerprint");
        candidate["scope"] = json!(format!("pull-request-merge:other/shop#{}", &mark[..10]));
        assert_eq!(repository(&candidate), None);
        for cmd in [
            "gh pr merge 1 --merge",
            "gh pr merge 0 --merge -R a/b",
            "gh pr merge 1 -R a/b --merge --admin",
            "gh pr merge 1 -R a/b --merge && echo foo",
            "gh pr merge 1 --merge -R a/b -R a/c",
        ] {
            assert!(!auth::unpinned_merge(cmd));
        }
    }
}
