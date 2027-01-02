//! The same operation asked more than once. An operation is what a request
//! does and where, read from what was filed: the wire's target, and for a
//! merge the repository and pull request. How it was asked — the words around
//! the command, the checkout, a declaration or the tool gate — is not part of
//! it. A link explains prompts. It never moves an answer.
use super::{field, label};
use crate::{auth, util};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// The wire's target as filed, with the fingerprint: for a tripwire or a
/// declaration that names a command, the fingerprint of this exact command in
/// this directory; for a contract, the words of its question.
fn scope(row: &Value) -> &str {
    let said = field(row, "scope");
    if said.is_empty() {
        field(row, "rule")
    } else {
        said
    }
}

fn segments(row: &Value) -> Vec<crate::shell::Segment> {
    auth::read(field(row, "command"), "")
        .into_iter()
        .filter(|s| s.remote.is_empty())
        .collect()
}

/// A pull request merge: its repository and number, the head when pinned.
/// The number is the operation; the head is its version.
fn merge(row: &Value) -> Option<(String, u64, Option<String>)> {
    segments(row)
        .into_iter()
        .find_map(|s| pull_request(s.args()))
}

fn pull_request(args: &[String]) -> Option<(String, u64, Option<String>)> {
    let mut words = args.iter().map(String::as_str);
    if words.next()? != "pr" || words.next()? != "merge" {
        return None;
    }
    let (mut repo, mut number, mut head) = (None, None, None);
    while let Some(word) = words.next() {
        match word {
            "-R" | "--repo" => repo = words.next(),
            "--match-head-commit" => head = words.next(),
            _ if word.starts_with("--repo=") => repo = Some(&word[7..]),
            _ if number.is_none() => number = word.parse::<u64>().ok().filter(|n| *n > 0),
            _ => {}
        }
    }
    let repo = repo
        .unwrap_or_default()
        .trim_end_matches('/')
        .to_ascii_lowercase();
    Some((repo, number?, head.map(|h| h.to_ascii_lowercase())))
}

/// A push: the remote and the branches it updates, however the refspec is
/// spelled. A branch is the operation; what it sends is its version.
fn push(row: &Value) -> Option<String> {
    const TAKES_A_VALUE: [&str; 7] = [
        "-o",
        "--push-option",
        "--repo",
        "--receive-pack",
        "--exec",
        "--server-option",
        "-c",
    ];
    for s in segments(row) {
        if s.name() != "git" || s.args().first().map(String::as_str) != Some("push") {
            continue;
        }
        let mut words = s.args()[1..].iter().map(String::as_str);
        let (mut remote, mut branches) = (None, Vec::new());
        while let Some(word) = words.next() {
            if TAKES_A_VALUE.contains(&word) {
                words.next();
            } else if !word.starts_with('-') {
                if remote.is_none() && !word.contains(':') {
                    remote = Some(word);
                    continue;
                }
                let spec = word.trim_start_matches('+');
                let dst = spec.rsplit_once(':').map_or(spec, |(_, d)| d);
                branches.push(dst.trim_start_matches("refs/heads/").to_string());
            }
        }
        if branches.is_empty() {
            return None;
        }
        branches.sort();
        return Some(format!(
            "push:{}:{}",
            remote.unwrap_or_default(),
            branches.join(",")
        ));
    }
    None
}

/// A workflow run with its inputs: one dispatch of those inputs is one operation.
fn dispatch(row: &Value) -> Option<String> {
    for s in segments(row) {
        if s.name() != "gh" || s.args().first().map(String::as_str) != Some("workflow") {
            continue;
        }
        let args = s.args();
        if args.get(1).map(String::as_str) != Some("run") {
            continue;
        }
        let mut words = args[3..].iter().map(String::as_str);
        let (mut r#ref, mut fields) = (None, Vec::new());
        while let Some(word) = words.next() {
            match word {
                "-f" | "--field" | "-F" | "--raw-field" => fields.push(words.next()),
                "-r" | "--ref" => r#ref = words.next(),
                _ if word.starts_with("--ref=") => r#ref = Some(&word[6..]),
                _ if word.starts_with("--field=") => fields.push(Some(&word[8..])),
                _ => {}
            }
        }
        if fields.is_empty() {
            return None;
        }
        let mut fields: Vec<&str> = fields.into_iter().map(Option::unwrap_or_default).collect();
        fields.sort();
        return Some(format!(
            "dispatch:{}:{}:{}",
            args[2],
            r#ref.unwrap_or_default(),
            fields.join(",")
        ));
    }
    None
}

/// What two filings must share to be the same operation: the project, and
/// what the first one does. The same kind of operation done to another
/// target, or with other inputs, is another operation. `None` when nothing
/// was filed that names a target.
pub(super) fn key(row: &Value) -> Option<String> {
    let project = field(row, "project");
    let scope = scope(row);
    if matches!(project.trim(), "" | auth::NO_PROJECT) || scope.trim().is_empty() {
        return None;
    }
    let name = merge(row)
        .map(|(repo, number, _)| format!("pull-request-merge:{repo}#{number}"))
        .or_else(|| push(row))
        .or_else(|| dispatch(row))
        .unwrap_or_else(|| format!("{}|{}", field(row, "scenario"), scope));
    Some(format!("{project}|{name}"))
}

#[derive(Default, Serialize)]
struct AtRefiling {
    pending: usize,
    approved_unused: usize,
    withdrawn_recently: usize,
    after_refusal: usize,
    closed_earlier: usize,
}

#[derive(Default, Serialize)]
struct Outcome {
    answered_again: usize,
    withdrawn: usize,
    expired_unanswered: usize,
    used: usize,
    pending: usize,
    other: usize,
}

#[derive(Default, Serialize)]
struct Heads {
    same: usize,
    changed: usize,
    unpinned: usize,
    not_a_merge: usize,
}

fn opened(row: &Value) -> Option<util::Moment> {
    util::parse_iso(field(row, "created")).ok()
}
fn ended(row: &Value) -> Option<util::Moment> {
    util::parse_iso(field(row, "decided")).ok()
}
fn spent_at(row: &Value) -> Option<util::Moment> {
    util::parse_iso(field(row, "used")).ok()
}

/// What the earlier filing was when the later one opened. Only what was
/// known at that moment: an answer, a withdrawal or a use after it is not seen.
fn at_refiling(prior: &Value, at: util::Moment) -> &'static str {
    if opened(prior).is_some_and(|o| o > at) {
        return "closed_earlier";
    }
    match ended(prior) {
        None => "pending",
        Some(end) if end >= at => "pending",
        Some(end) => match label(prior) {
            Some(true) => match spent_at(prior) {
                Some(used) if used <= at => "closed_earlier",
                _ if at - end <= chrono::Duration::hours(12) => "approved_unused",
                _ => "closed_earlier",
            },
            Some(false) => "after_refusal",
            None if prior["state"] == "withdrawn"
                && prior["via"] == "asker"
                && at - end <= chrono::Duration::minutes(15) =>
            {
                "withdrawn_recently"
            }
            None => "closed_earlier",
        },
    }
}

fn outcome(row: &Value, now: util::Moment) -> &'static str {
    match label(row) {
        Some(_) if row["state"] == "used" => "used",
        Some(_) => "answered_again",
        None if row["state"] == "withdrawn" => "withdrawn",
        None if row["state"] == "expired" => "expired_unanswered",
        None if row["state"] == auth::PENDING && ended(row).is_none_or(|e| e > now) => "pending",
        None => "other",
    }
}

fn kind(key: &str) -> &str {
    let name = key.rsplit_once('|').map_or(key, |(_, n)| n);
    name.split([':', '#']).next().unwrap_or(name)
}

pub(super) fn report(rows: &[Value], now: util::Moment) -> Value {
    let mut groups: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for row in rows {
        let (Some(key), Some(at)) = (key(row), opened(row)) else {
            continue;
        };
        if at <= now {
            groups.entry(key).or_default().push(row);
        }
    }
    let (mut first, mut refiled, mut prompted_first, mut prompted_refiled) = (0, 0, 0, 0);
    let mut seen = AtRefiling::default();
    let mut refiled_outcome = Outcome::default();
    let mut heads = Heads::default();
    let mut differing = 0;
    let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
    let mut decisions: Vec<(util::Moment, &str)> = Vec::new();
    for row in rows {
        let Some(key) = key(row) else { continue };
        let Some(at) = opened(row) else {
            continue;
        };
        if at > now {
            continue;
        }
        let Some(prior) = groups[&key]
            .iter()
            .filter(|r| opened(r).is_some_and(|o| o < at))
            .next_back()
        else {
            first += 1;
            prompted_first += usize::from(row["notified"] == true);
            continue;
        };
        refiled += 1;
        prompted_refiled += usize::from(row["notified"] == true);
        // The kind of operation: what comes before its target and inputs.
        *by_kind.entry(kind(&key).to_string()).or_default() += 1;
        match at_refiling(prior, at) {
            "pending" => seen.pending += 1,
            "approved_unused" => seen.approved_unused += 1,
            "withdrawn_recently" => seen.withdrawn_recently += 1,
            "after_refusal" => seen.after_refusal += 1,
            _ => seen.closed_earlier += 1,
        }
        match outcome(row, now) {
            "used" => refiled_outcome.used += 1,
            "answered_again" => refiled_outcome.answered_again += 1,
            "withdrawn" => refiled_outcome.withdrawn += 1,
            "expired_unanswered" => refiled_outcome.expired_unanswered += 1,
            "pending" => refiled_outcome.pending += 1,
            _ => refiled_outcome.other += 1,
        }
        if let (Some(yes), Some(prior_yes)) = (label(row), label(prior)) {
            differing += usize::from(yes != prior_yes);
        }
        if label(row) == Some(true) {
            decisions.push((ended(row).unwrap_or(at), field(row, "scope")));
        }
        match (merge(prior), merge(row)) {
            (Some((_, _, older)), Some((_, _, newer))) => {
                match (older.as_deref(), newer.as_deref()) {
                    (Some(a), Some(b)) if a == b => heads.same += 1,
                    (Some(_), Some(_)) => heads.changed += 1,
                    _ => heads.unpinned += 1,
                }
            }
            _ => heads.not_a_merge += 1,
        }
    }
    decisions.sort();
    decisions.dedup();
    let repeat_decisions = decisions.len();
    json!({
        "schema":"harness.auth.chains/v1",
        "chains": groups.values().filter(|g| g.len() > 1).count(),
        "requests": first + refiled,
        "first_asks": first,
        "refiled": refiled,
        "prompted_first_asks": prompted_first,
        "prompted_refiled": prompted_refiled,
        "refiled_by_kind": by_kind,
        "at_refiling": seen,
        "refiled_outcome": refiled_outcome,
        "heads": heads,
        "repeat_decisions": repeat_decisions,
        "differing_answer_pairs": differing,
        "note":"A link explains prompts; it moves no answer. Counts are of retained requests, not of what anyone read."
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, created: &str, scope: &str, command: &str) -> Value {
        json!({"id":id,"project":"p@a","scenario":"shared-change","scope":scope,
            "rule":"","command":command,"fingerprint":auth::fingerprint(command),
            "created":created,"decided":"","state":"pending","via":"","notified":true})
    }
    const PIN: &str = "gh pr merge 12 --repo acme/shop --squash --match-head-commit ";
    const A: &str = "0000000000000000000000000000000000000001";
    const B: &str = "0000000000000000000000000000000000000002";
    fn at(text: &str) -> util::Moment {
        util::parse_iso(text).unwrap()
    }

    #[test]
    fn a_merge_is_its_repository_and_pull_request_however_asked() {
        let one = row(
            "a",
            "2027-01-01T00:00:00Z",
            "pull-request-merge:acme/shop",
            &format!("{PIN}{A}"),
        );
        let two = row(
            "b",
            "2027-01-01T01:00:00Z",
            "pull-request-merge:acme/shop",
            &format!(
                "cd x && gh pr merge 12 --match-head-commit {A} --squash -R acme/shop | tail -3"
            ),
        );
        let three = row(
            "c",
            "2027-01-01T02:00:00Z",
            "feat/x#abc",
            &format!("{PIN}{B}"),
        );
        assert_eq!(key(&one), key(&two));
        assert_eq!(key(&one), key(&three));
        let other = row(
            "d",
            "2027-01-01T03:00:00Z",
            "pull-request-merge:acme/shop",
            "gh pr merge 13 --repo acme/shop",
        );
        assert_ne!(key(&one), key(&other));
        let mut elsewhere = row(
            "e",
            "2027-01-01T03:00:00Z",
            "pull-request-merge:acme/shop",
            &format!("{PIN}{A}"),
        );
        elsewhere["project"] = json!("q@b");
        assert_ne!(key(&elsewhere), key(&one));
    }

    #[test]
    fn a_push_is_its_remote_and_branch_however_the_refspec_is_spelled() {
        let short = row(
            "a",
            "2027-01-01T00:00:00Z",
            "proj#1",
            "git push -u origin feat/x",
        );
        let full = row(
            "b",
            "2027-01-01T01:00:00Z",
            "proj#2",
            "git push origin 1234567890123456789012345678901234567890:refs/heads/feat/x",
        );
        assert_eq!(key(&short), key(&full));
        let other = row(
            "c",
            "2027-01-01T02:00:00Z",
            "proj#3",
            "git push origin feat/y",
        );
        assert_ne!(key(&short), key(&other));
    }

    #[test]
    fn a_dispatch_is_its_workflow_and_inputs() {
        let one = row("a", "2027-01-01T00:00:00Z", "release#1", "gh workflow run release.yml --repo acme/shop --ref main -f commit=1111111111111111111111111111111111111111");
        let same = row("b", "2027-01-01T01:00:00Z", "release#2", "gh workflow run release.yml -f commit=1111111111111111111111111111111111111111 --ref main");
        let next = row("c", "2027-01-01T02:00:00Z", "release#3", "gh workflow run release.yml --repo acme/shop --ref main -f commit=2222222222222222222222222222222222222222");
        assert_eq!(key(&one), key(&same));
        assert_ne!(key(&one), key(&next));
    }

    #[test]
    fn what_is_only_read_from_words_links_when_asked_again_word_for_word() {
        let one = row("a", "2027-01-01T00:00:00Z", "contract#7f63a39d1139", "");
        let copy = row("b", "2027-01-01T01:00:00Z", "contract#7f63a39d1139", "");
        let other_question = row("c", "2027-01-01T02:00:00Z", "contract#20cfc6649183", "");
        assert_eq!(key(&one), key(&copy));
        assert_ne!(key(&one), key(&other_question));
        let mut older = row("d", "2027-01-01T03:00:00Z", "", "");
        older["scope"] = json!("");
        older["rule"] = json!("contract#7f63a39d1139");
        assert_eq!(key(&older), key(&one));
        // The same words about another scenario are another question.
        let mut elsewhere = row("e", "2027-01-01T04:00:00Z", "contract#7f63a39d1139", "");
        elsewhere["scenario"] = json!("owner-decision");
        assert_ne!(key(&elsewhere), key(&one));
    }

    #[test]
    fn a_request_without_a_project_or_target_stays_out_of_every_chain() {
        let mut no_project = row(
            "a",
            "2027-01-01T00:00:00Z",
            "pull-request-merge:acme/shop",
            "gh pr merge 12",
        );
        no_project["project"] = json!("-");
        assert!(key(&no_project).is_none());
        let mut no_target = row(
            "a",
            "2027-01-01T00:00:00Z",
            "pull-request-merge:acme/shop",
            "gh pr merge 12",
        );
        no_target["scope"] = json!("");
        no_target["rule"] = json!("");
        assert!(key(&no_target).is_none());
    }

    fn settled(mut r: Value, decided: &str, state: &str, via: &str) -> Value {
        r["decided"] = json!(decided);
        r["state"] = json!(state);
        r["via"] = json!(via);
        r
    }

    #[test]
    fn the_state_of_the_earlier_filing_is_read_at_the_later_opening() {
        let asked = row(
            "a",
            "2027-01-01T00:00:00Z",
            "pull-request-merge:acme/shop",
            &format!("{PIN}{A}"),
        );
        // An answer of 05:00 has not happened at 01:00.
        let answered_later = settled(asked.clone(), "2027-01-01T05:00:00Z", "used", "tty");
        assert_eq!(
            at_refiling(&answered_later, at("2027-01-01T01:00:00Z")),
            "pending"
        );
        let approved = settled(asked.clone(), "2027-01-01T00:10:00Z", "expired", "tty");
        assert_eq!(
            at_refiling(&approved, at("2027-01-01T01:00:00Z")),
            "approved_unused"
        );
        assert_eq!(
            at_refiling(&approved, at("2027-01-02T01:00:00Z")),
            "closed_earlier"
        );
        let withdrawn = settled(asked.clone(), "2027-01-01T00:05:00Z", "withdrawn", "asker");
        assert_eq!(
            at_refiling(&withdrawn, at("2027-01-01T00:10:00Z")),
            "withdrawn_recently"
        );
        assert_eq!(
            at_refiling(&withdrawn, at("2027-01-01T01:00:00Z")),
            "closed_earlier"
        );
        let mut refused = settled(asked.clone(), "2027-01-01T00:10:00Z", "denied", "tty");
        refused["implicit_denial"] = json!(false);
        assert_eq!(
            at_refiling(&refused, at("2027-01-01T01:00:00Z")),
            "after_refusal"
        );
        // Spending it before the later filing is a closed one.
        let mut spent = settled(asked, "2027-01-01T00:10:00Z", "used", "tty");
        spent["used"] = json!("2027-01-01T00:20:00Z");
        assert_eq!(
            at_refiling(&spent, at("2027-01-01T01:00:00Z")),
            "closed_earlier"
        );
    }

    #[test]
    fn the_report_counts_what_was_prompted_and_what_was_answered_twice() {
        let now = at("2027-01-05T00:00:00Z");
        let first = settled(
            row(
                "a",
                "2027-01-01T00:00:00Z",
                "pull-request-merge:acme/shop",
                &format!("{PIN}{A}"),
            ),
            "2027-01-01T00:10:00Z",
            "expired",
            "tty",
        );
        let second = settled(
            row(
                "b",
                "2027-01-01T01:00:00Z",
                "pull-request-merge:acme/shop",
                &format!("{PIN}{B}"),
            ),
            "2027-01-01T01:10:00Z",
            "used",
            "chat",
        );
        let mut other = row(
            "c",
            "2027-01-01T02:00:00Z",
            "production#1",
            "vercel deploy --prod",
        );
        other["notified"] = json!(false);
        let report = report(&[first, second, other], now);
        assert_eq!(report["chains"], 1);
        assert_eq!(report["first_asks"], 2);
        assert_eq!(report["refiled"], 1);
        assert_eq!(report["prompted_first_asks"], 1);
        assert_eq!(report["prompted_refiled"], 1);
        assert_eq!(report["refiled_by_kind"]["pull-request-merge"], 1);
        assert_eq!(report["at_refiling"]["approved_unused"], 1);
        assert_eq!(report["refiled_outcome"]["used"], 1);
        // The human answered the same operation twice.
        assert_eq!(report["repeat_decisions"], 1);
        assert_eq!(report["differing_answer_pairs"], 0);
        assert_eq!(report["heads"]["changed"], 1);
    }

    #[test]
    fn answers_that_differ_within_a_chain_are_counted_never_hidden() {
        let now = at("2027-01-05T00:00:00Z");
        let mut refused = settled(
            row(
                "a",
                "2027-01-01T00:00:00Z",
                "pull-request-merge:acme/shop",
                &format!("{PIN}{A}"),
            ),
            "2027-01-01T00:10:00Z",
            "denied",
            "tty",
        );
        refused["implicit_denial"] = json!(false);
        let approved = settled(
            row(
                "b",
                "2027-01-01T01:00:00Z",
                "pull-request-merge:acme/shop",
                &format!("{PIN}{B}"),
            ),
            "2027-01-01T01:10:00Z",
            "used",
            "chat",
        );
        let report = report(&[refused, approved], now);
        assert_eq!(report["at_refiling"]["after_refusal"], 1);
        assert_eq!(report["differing_answer_pairs"], 1);
        assert_eq!(report["repeat_decisions"], 1);
    }
}
