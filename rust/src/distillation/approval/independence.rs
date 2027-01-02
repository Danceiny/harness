//! Audit predictions already frozen at the split. A later link can exclude
//! a whole connected group, but can never supply a feature or a prediction.
use super::{family, field, first, preflight, Case, Score};
use crate::{auth, github_sync, util::Moment};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn tasks<'a>(c: &'a Case<'_>) -> impl Iterator<Item = Option<(&'a str, &'a str)>> {
    let project = field(c.row, "project").trim();
    std::iter::once(field(c.row, "task"))
        .chain(c.sibling_tasks.iter().copied())
        .map(move |t| {
            let task = t.trim();
            (!matches!(project, "" | "-") && !matches!(task, "" | "-")).then_some((project, task))
        })
}

fn merge_scope(row: &Value) -> Option<String> {
    let scope = family(field(row, "scope"));
    if let Some(repo) = scope.strip_prefix("pull-request-merge:") {
        return Some(repo.to_ascii_lowercase());
    }
    // A declaration may carry a custom or default scope. The same parser
    // as the gate detects the operation without resolving a local remote.
    let commands = auth::read(field(row, "command"), "");
    let mut merges = commands
        .iter()
        .filter_map(crate::environments::merge_repository);
    if let Some(repo) = merges.next() {
        if merges.next().is_some() {
            return Some(String::new());
        }
        return Some(repo.unwrap_or_default().to_ascii_lowercase());
    }
    (row["rule"] == "shared-change.pull-request-merge" || scope == "pull-request-merge")
        .then(String::new)
}

fn pull_request(row: &Value) -> Option<(String, u64)> {
    let scope = field(row, "scope");
    if !scope.starts_with("pull-request-merge:") || row["scenario"] != auth::SHARED_CHANGE {
        return None;
    }
    let (repo, number, _) = if row["origin"] == "declared" {
        let (target, suffix) = scope.split_once('#')?;
        let mark = field(row, "fingerprint");
        if suffix != mark.get(..10)? {
            return None;
        }
        // Validate the full fingerprint and the explicit repository just as
        // for a tool request. A new head on the same PR is not a new incident.
        github_sync::merge_target(&json!({
            "scenario":auth::SHARED_CHANGE, "rule":"shared-change.pull-request-merge",
            "scope":target, "command":row["command"], "fingerprint":mark
        }))?
    } else {
        github_sync::merge_target(row)
            .or_else(|| github_sync::merge_target(&preflight::nested_merge(row)?))?
    };
    Some((repo.to_ascii_lowercase(), number))
}

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

pub(super) fn report(data: &[Case<'_>], cutoff: Option<Moment>, frozen: &[Option<bool>]) -> Value {
    let mut by_task = BTreeMap::new();
    let mut prs = BTreeMap::new();
    let mut unresolved = BTreeSet::new();
    let scopes: Vec<_> = data.iter().map(|c| merge_scope(c.row)).collect();
    let mut unknown_merge = vec![false; data.len()];
    let mut parent: Vec<_> = (0..data.len()).collect();
    for (i, c) in data.iter().enumerate() {
        let same_tasks = tasks(c).flatten().filter_map(|key| by_task.insert(key, i));
        let same_pr = if let Some(key) = super::at_opening(c.row).as_deref().and_then(pull_request)
        {
            prs.insert(key, i)
        } else {
            if let Some(scope) = &scopes[i] {
                unknown_merge[i] = true;
                unresolved.insert(scope.as_str());
            }
            None
        };
        for other in same_tasks.chain(same_pr) {
            let a = root(&mut parent, i);
            let b = root(&mut parent, other);
            parent[a] = b;
        }
    }
    let mut groups = BTreeMap::<usize, Vec<usize>>::new();
    for i in 0..data.len() {
        groups.entry(root(&mut parent, i)).or_default().push(i);
    }
    let (mut independent, mut overlap, mut unknown) = (0usize, 0usize, 0usize);
    let (mut approvals, mut denials) = (0usize, 0usize);
    let mut score = Score::default();
    for group in groups.values() {
        let held = group
            .iter()
            .filter(|&&i| cutoff.is_some_and(|at| data[i].opened >= at))
            .count();
        if held == 0 {
            continue;
        }
        // An unresolved PR in the older partition can be the very PR
        // under test. Its own group need not have any held-out rows.
        if group.iter().any(|&i| {
            unknown_merge[i]
                || tasks(&data[i]).any(|t| t.is_none())
                || scopes[i]
                    .as_deref()
                    .is_some_and(|repo| unresolved.contains("") || unresolved.contains(repo))
        }) {
            unknown += held;
            continue;
        }
        if held != group.len() {
            overlap += held;
            continue;
        }
        independent += 1;
        for &i in group {
            let c = &data[i];
            score.observe(frozen.get(i).copied().flatten(), c.yes);
            if c.yes {
                approvals += 1;
            } else if auth::explicit_denial(first(c.row)) {
                denials += 1;
            }
        }
    }
    let rows = score.correct + score.wrong + score.abstained;
    // With every row explicit and both outcomes present, two nonempty
    // independent groups guarantee a cross-group pair of opposite answers.
    let eligible = frozen.len() == data.len()
        && overlap + unknown == 0
        && unresolved.is_empty()
        && independent >= 2
        && approvals > 0
        && denials > 0
        && approvals + denials == rows
        && score.correct == rows;
    json!({"holdout_rows":rows+overlap+unknown, "independent_groups":independent,
        "independent_rows":rows, "overlap_rows":overlap, "unknown_rows":unknown,
        "unresolved_merges":unknown_merge.iter().filter(|&&v| v).count(),
        "explicit_approvals":approvals, "explicit_denials":denials, "score":score,
        "eligible_for_target":eligible})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util;

    fn at(s: i64) -> Moment {
        util::parse_iso("2027-01-01T00:00:00Z").unwrap() + chrono::Duration::seconds(s)
    }

    fn row(task: &str, s: i64, yes: bool) -> Value {
        json!({"task":task, "project":"demo@one", "created":util::iso(at(s)),
            "decided":util::iso(at(s+1)), "state":if yes {"used"} else {"denied"}, "via":"chat"})
    }

    fn evaluate(rows: &[Value], predictions: &[Option<bool>]) -> Value {
        let data = super::super::cases(rows, at(100));
        report(&data, Some(at(10)), predictions)
    }

    #[test]
    fn custom_scopes_cannot_hide_a_merge_from_the_independence_audit() {
        let _home = crate::testutil::Home::new("merge-scope-");
        for command in [
            "gh pr merge 2 --repo acme/shop --merge",
            "gh -R acme/shop pr merge 2 --merge",
            "gh api -X PUT repos/acme/shop/pulls/2/merge",
            "glab mr accept 2 --repo=acme/shop",
            "gh pr merge 2 --merge",
        ] {
            let mut earlier = merge("T-a", 1, 2, true);
            let mark = auth::fingerprint(command);
            earlier["command"] = json!(command);
            earlier["fingerprint"] = json!(mark);
            for scope in ["shared-change", "custom", "pull-request-merge"] {
                earlier["scope"] = json!(format!("{scope}#{}", &mark[..10]));
                let rows = [
                    earlier.clone(),
                    merge("T-b", 11, 2, false),
                    row("T-c", 12, false),
                ];
                let audit = evaluate(&rows, &[None, Some(true), Some(false)]);
                assert_eq!(audit["unknown_rows"], 1, "{command}");
                assert_eq!(audit["eligible_for_target"], false);
            }
        }
        for command in ["gh pr merge --help", "gh api repos/acme/shop/pulls/2/merge"] {
            assert!(merge_scope(&json!({"command":command})).is_none());
        }
    }

    #[test]
    fn a_shared_contract_links_all_its_tasks_but_still_counts_once() {
        let mut a = row("T-a", 1, true);
        a["origin"] = json!("contract");
        let mut b = a.clone();
        b["task"] = json!("T-b");
        let mut rows = [a, b, row("T-b", 10, true), row("T-c", 12, false)];
        let predictions = [None, Some(true), Some(false)];
        for _ in 0..2 {
            let report = evaluate(&rows, &predictions);
            assert_eq!(report["holdout_rows"], 2);
            assert_eq!(report["overlap_rows"], 1);
            assert_eq!(report["eligible_for_target"], false);
            rows.swap(0, 1);
        }
    }

    #[test]
    fn independent_holdout_requires_complete_predictions_and_distinct_groups() {
        let mut rows = [row("T-a", 10, true), row("T-a", 11, false)];
        let correct = [Some(true), Some(false)];
        let tied = evaluate(&rows, &correct);
        assert_eq!(tied["independent_groups"], 1);
        assert_eq!(tied["eligible_for_target"], false);
        rows[1]["project"] = json!("demo@two");
        let fresh = evaluate(&rows, &correct);
        assert_eq!(fresh["independent_groups"], 2);
        assert_eq!(fresh["score"]["correct"], 2);
        assert_eq!(fresh["eligible_for_target"], true);
        let missed = evaluate(&rows, &[None, Some(true)]);
        assert_eq!(
            missed["score"],
            json!({"correct":0,"wrong":1,"abstained":1,"false_positive":1})
        );
        assert_eq!(missed["eligible_for_target"], false);
        rows[1]["via"] = json!("tty");
        let legacy = evaluate(&rows, &correct);
        assert_eq!(legacy["explicit_denials"], 0);
        assert_eq!(legacy["eligible_for_target"], false);
        rows[1]["implicit_denial"] = json!(false);
        assert_eq!(evaluate(&rows, &correct)["eligible_for_target"], true);
        rows[1].as_object_mut().unwrap().remove("task");
        let unknown = evaluate(&rows, &correct);
        assert_eq!(unknown["unknown_rows"], 1);
        assert_eq!(unknown["independent_rows"], 1);
        assert_eq!(unknown["eligible_for_target"], false);
    }

    fn merge(task: &str, s: i64, number: usize, declared: bool) -> Value {
        let repo = if declared { "Acme/Shop" } else { "acme/shop" };
        let cmd = format!("gh pr merge {number} -R {repo} --squash --match-head-commit {s:040x}");
        let mark = auth::fingerprint(&cmd);
        let mut r = row(task, s, true);
        r["scenario"] = json!("shared-change");
        r["origin"] = json!(if declared { "declared" } else { "tripwire" });
        r["rule"] = json!(if declared {
            ""
        } else {
            "shared-change.pull-request-merge"
        });
        let suffix = if declared {
            format!("#{}", &mark[..10])
        } else {
            String::new()
        };
        r["scope"] = json!(format!("pull-request-merge:{repo}{suffix}"));
        r["command"] = json!(cmd);
        r["fingerprint"] = json!(mark);
        r
    }

    #[test]
    fn independent_holdout_quarantines_transitive_links_and_late_training_answers() {
        let _home = crate::testutil::Home::new("independent-holdout-");
        let mut prior = merge("T-history", 1, 7, false);
        prior["decided"] = json!(util::iso(at(50)));
        let mut rows = [
            prior,
            merge("T-b", 10, 7, true),
            merge("T-b", 12, 8, false),
            merge("T-c", 14, 8, true),
            row("T-new", 16, true),
            row("T-second", 18, false),
        ];
        let guesses = [None, None, None, Some(true), Some(false), None];
        let result = evaluate(&rows, &guesses);
        assert_eq!(result["holdout_rows"], 5);
        assert_eq!(result["overlap_rows"], 3);
        assert_eq!(result["independent_groups"], 2);
        assert_eq!(result["score"]["correct"], 2);
        assert_eq!(result["eligible_for_target"], false);
        assert!(!result.to_string().contains("acme"));
        rows.reverse();
        assert_eq!(result, evaluate(&rows, &guesses));
        rows[4]["scope"] = json!("pull-request-merge:Acme/Shop#wrong");
        assert!(pull_request(&rows[4]).is_none());
        rows[4] = merge("", 10, 7, true);
        let unknown = evaluate(&rows, &guesses);
        assert_eq!(unknown["unknown_rows"], 1);
        assert_eq!(unknown["eligible_for_target"], false);
    }
}
