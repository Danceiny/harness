//! The same operation asked more than once. An operation is what a request
//! does and where, read from what was filed: the wire's target, and for a
//! merge the repository and pull request. How it was asked — the words around
//! the command, the checkout, a declaration or the tool gate — is not part of
//! it. A link explains prompts. It never moves an answer.
use super::{field, label};
use crate::{auth, config, util};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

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

/// What a filing does, and the name only this operation answers to.
struct Operation {
    /// The kind of operation, from the reader that recognised a target.
    kind: &'static str,
    /// The operation's name: the project and the target it names.
    key: String,
}

/// The kind of question when nothing filed names a target: what filed it.
/// The ledger kinds a request the same way, by its origin.
fn question_kind(row: &Value) -> &'static str {
    match field(row, "origin") {
        auth::INCIDENT | auth::SECRET | "contract" => "contract",
        "declared" => "declared",
        _ => "tripwire",
    }
}

/// One filing's operation: the kind of thing it does, and the name only this
/// operation answers to. The kind comes from the reader that recognised a
/// target — never from reading the name back. `None` when nothing was filed
/// that names anything.
fn operation(row: &Value) -> Option<Operation> {
    let project = field(row, "project");
    let said = scope(row);
    if matches!(project.trim(), "" | auth::NO_PROJECT) || said.trim().is_empty() {
        return None;
    }
    let (kind, name) = if let Some((repo, number, _)) = merge(row, said) {
        (
            "pull-request-merge",
            format!("pull-request-merge:{repo}#{number}"),
        )
    } else if let Some(name) = push(row) {
        ("push", name)
    } else if let Some(name) = dispatch(row) {
        ("dispatch", name)
    } else {
        (
            question_kind(row),
            format!("{}|{}", field(row, "scenario"), said),
        )
    };
    Some(Operation {
        kind,
        key: format!("{project}|{name}"),
    })
}

/// A pull request merge: its repository and number, the head when pinned.
/// The number is the operation; the head is its version. When the command
/// names no repository, the scope's does — and a command of another
/// repository never joins this one.
fn merge(row: &Value, said: &str) -> Option<(String, u64, Option<String>)> {
    let from_scope = || -> Option<String> {
        said.strip_prefix("pull-request-merge:")?
            .split('#')
            .next()
            .map(str::to_string)
    };
    segments(row).into_iter().find_map(|s| {
        // The repository's own reader says whether this segment is a merge
        // at all, and which repository it names when it does.
        let named = crate::environments::merge_repository(&s)?;
        let (repo, number, head) =
            if s.name() == "gh" && s.args().first().map(String::as_str) == Some("api") {
                api_merge(s.args())?
            } else {
                pull_request(s.args()).and_then(|(repo, number, head)| {
                    repo.or_else(|| named.clone())
                        .or_else(from_scope)
                        .map(|repo| (repo, number, head))
                })?
            };
        Some((
            repo.trim_end_matches('/').to_ascii_lowercase(),
            number,
            head.map(|h| h.to_ascii_lowercase()),
        ))
    })
}

/// A merge posted through the API itself: `gh api repos/o/r/pulls/12/merge`.
fn api_merge(args: &[String]) -> Option<(String, u64, Option<String>)> {
    args.iter().find_map(|word| {
        let path = word.trim_start_matches('/');
        let rest = path.strip_prefix("repos/")?;
        let (repo, tail) = rest.split_once("/pulls/")?;
        let mut tail = tail.split('/');
        let number = tail.next()?.parse::<u64>().ok().filter(|n| *n > 0)?;
        if tail.next() != Some("merge") {
            return None;
        }
        Some((repo.to_string(), number, None))
    })
}

/// A pull request merge through `gh` or `glab`: its number, the head pinned
/// to it, and the repository when the command names one. Words of prose ride
/// in flags, before or after the number, and must not be read as one.
fn pull_request(args: &[String]) -> Option<(Option<String>, u64, Option<String>)> {
    // Flags whose value is prose: none of it is a pull request number.
    const PROSE: [&str; 8] = [
        "-b",
        "--body",
        "-t",
        "--subject",
        "-F",
        "--body-file",
        "-A",
        "--author-email",
    ];
    let mut words = args.iter().map(String::as_str);
    let (mut repo, mut number, mut head) = (None, None, None);
    while let Some(word) = words.next() {
        match word {
            "-R" | "--repo" => repo = words.next(),
            "--match-head-commit" => head = words.next(),
            _ if word.starts_with("--repo=") => repo = Some(&word[7..]),
            _ if word.starts_with("--match-head-commit=") => {
                head = word.strip_prefix("--match-head-commit=")
            }
            _ if word.starts_with("-R") => repo = Some(&word[2..]),
            _ if PROSE.contains(&word) => {
                words.next();
            }
            _ if number.is_none() => number = word.parse::<u64>().ok().filter(|n| *n > 0),
            _ => {}
        }
    }
    Some((repo.map(str::to_string), number?, head.map(str::to_string)))
}

/// How a push updates: an ordinary push, a forced update or a deletion are
/// operations of their own and never join each other.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PushMode {
    Push,
    Force,
    Delete,
}

impl PushMode {
    fn name(self) -> &'static str {
        match self {
            PushMode::Push => "push",
            PushMode::Force => "force",
            PushMode::Delete => "delete",
        }
    }
}

/// A push: the remote and the branches it updates, however the refspec is
/// spelled — global git options, `--repo=<url>` and a URL or SCP remote
/// included. A branch is the operation; what it sends is its version.
fn push(row: &Value) -> Option<String> {
    // Flags whose value is not a remote or a branch.
    const VALUED: [&str; 5] = [
        "-o",
        "--push-option",
        "--receive-pack",
        "--exec",
        "--server-option",
    ];
    for s in segments(row) {
        let git = crate::tripwires::git_command(&s);
        if git.subcommand != "push" {
            continue;
        }
        let mut words = git.args.iter().map(String::as_str);
        let (mut flag_repo, mut forced, mut deleted) = (None, false, false);
        let mut positionals: Vec<&str> = Vec::new();
        while let Some(word) = words.next() {
            match word {
                "--repo" => flag_repo = words.next(),
                _ if word.starts_with("--repo=") => flag_repo = Some(&word[7..]),
                "-d" | "--delete" => deleted = true,
                "-f" | "--force" => forced = true,
                _ if word.starts_with("--force") => forced = true,
                _ if VALUED.contains(&word) => {
                    words.next();
                }
                _ if word.starts_with('-') => {}
                _ => positionals.push(word),
            }
        }
        let (remote, specs) = if let Some(repo) = flag_repo {
            (repo, positionals.as_slice())
        } else if positionals.len() >= 2 {
            // The first word names where: a name, a URL or an SCP spelling.
            (positionals[0], &positionals[1..])
        } else {
            // A remote alone pushes what it is configured to; a bare branch
            // pushes to a remote nobody named. Neither files a target.
            return None;
        };
        let mut branches = Vec::new();
        for spec in specs {
            if spec.starts_with('+') {
                forced = true;
            }
            let spec = spec.trim_start_matches('+');
            let dst = spec.rsplit_once(':').map_or(spec, |(_, dst)| dst);
            if spec
                .split_once(':')
                .is_some_and(|(source, _)| source.is_empty())
            {
                deleted = true;
            }
            branches.push(dst.trim_start_matches("refs/heads/").to_string());
        }
        if branches.is_empty() {
            return None;
        }
        let mode = if deleted {
            PushMode::Delete
        } else if forced {
            PushMode::Force
        } else {
            PushMode::Push
        };
        branches.sort();
        return Some(format!(
            "push:{}:{}:{}",
            mode.name(),
            remote,
            branches.join(",")
        ));
    }
    None
}

/// A workflow run with its inputs: one dispatch of those inputs is one
/// operation. Flags may stand before the workflow's name; the fields are its
/// inputs however they are spelled.
fn dispatch(row: &Value) -> Option<String> {
    for s in segments(row) {
        if s.name() != "gh" || s.args().first().map(String::as_str) != Some("workflow") {
            continue;
        }
        let args = s.args();
        if args.get(1).map(String::as_str) != Some("run") {
            continue;
        }
        let mut words = args[2..].iter().map(String::as_str);
        let (mut repo, mut r#ref, mut fields, mut workflow) = (None, None, Vec::new(), None);
        while let Some(word) = words.next() {
            match word {
                "-R" | "--repo" => repo = words.next(),
                "-r" | "--ref" => r#ref = words.next(),
                "-f" | "-F" | "--field" | "--raw-field" => fields.push(words.next()),
                _ if word.starts_with("--repo=") => repo = Some(&word[7..]),
                _ if word.starts_with("--ref=") => r#ref = Some(&word[6..]),
                _ if word.starts_with("--field=") => fields.push(Some(&word[8..])),
                _ if word.starts_with("--raw-field=") => fields.push(Some(&word[12..])),
                _ if word.starts_with("-R") => repo = Some(&word[2..]),
                _ if word.starts_with("-r") => r#ref = Some(&word[2..]),
                _ if word.starts_with("-f") || word.starts_with("-F") => {
                    fields.push(Some(&word[2..]))
                }
                _ if word.starts_with('-') => {}
                _ if workflow.is_none() => workflow = Some(word),
                _ => {}
            }
        }
        let Some(workflow) = workflow else { continue };
        if fields.is_empty() {
            return None;
        }
        let mut fields: Vec<&str> = fields.into_iter().map(Option::unwrap_or_default).collect();
        fields.sort();
        return Some(format!(
            "dispatch:{}:{}:{}:{}",
            repo.unwrap_or_default(),
            workflow,
            r#ref.unwrap_or_default(),
            fields.join(",")
        ));
    }
    None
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

/// How long an approval of this filing stays good: half an hour on a red
/// line, otherwise the engineer's setting, four hours when it is unset or
/// cannot be read. The ledger expires approvals the same way.
fn approval_window(prior: &Value) -> chrono::Duration {
    let hours = config::load_engineer()
        .map(|loaded| loaded.auth.approval_ttl_hours)
        .unwrap_or_default();
    let hours = if hours == 0 { 4 } else { hours };
    let ttl = chrono::Duration::hours(hours);
    if auth::red(prior) {
        ttl.min(chrono::Duration::minutes(30))
    } else {
        ttl
    }
}

/// What the earlier filing was when the later one opened. Only what was
/// known at that moment: an answer, a withdrawal or a use after it is not
/// seen. The prior is known to have opened before `at`.
fn at_refiling(prior: &Value, at: util::Moment) -> &'static str {
    // A reconsidered filing's first answer was known when it happened,
    // whatever became of the row later.
    let first_denial = prior
        .get("prior_denial")
        // Nobody chose a keyboard default: it stopped that filing, and says nothing for the next.
        .filter(|denial| denial["implicit_denial"] != true)
        .and_then(|denial| util::parse_iso(field(denial, "decided")).ok());
    if first_denial.is_some_and(|denied| denied < at) {
        return "after_refusal";
    }
    let Some(end) = ended(prior).filter(|end| *end < at) else {
        return "pending";
    };
    match label(prior) {
        Some(true) => match spent_at(prior) {
            // Spent before the later filing: a closed one.
            Some(used) if used <= at => "closed_earlier",
            // A native approval is spent in one step: the ledger writes
            // `used` and never a `used` moment, so the answer itself is
            // when it was spent.
            None if prior["state"] == "used" => "closed_earlier",
            // An approval still within its life at `at` — whatever became
            // of it later.
            _ if at - end <= approval_window(prior) => "approved_unused",
            _ => "closed_earlier",
        },
        Some(false) => "after_refusal",
        // A requester's withdrawal is recent only when nothing about the
        // row says anyone had answered it.
        None if super::preflight::requester_without_answer_evidence(prior)
            && at - end <= chrono::Duration::minutes(15) =>
        {
            "withdrawn_recently"
        }
        None => "closed_earlier",
    }
}

/// What the human's answer to a filing now stands as. A reconsideration
/// replaced the first answer's effect, not the fact that the filing was
/// answered: read the row as it stands, not its first answer.
fn answered(row: &Value) -> Option<bool> {
    if row.get("prior_denial").is_none() {
        return label(row);
    }
    match field(row, "via") {
        "" | "asker" => None,
        _ => match field(row, "state") {
            "used" | "approved" | "expired" => Some(true),
            "denied" if row["implicit_denial"] != true => Some(false),
            _ => None,
        },
    }
}

fn outcome(row: &Value, now: util::Moment) -> &'static str {
    if row["state"] == "used" {
        return "used";
    }
    match answered(row) {
        Some(_) => "answered_again",
        None if row["state"] == "withdrawn" => "withdrawn",
        None if row["state"] == "expired" => "expired_unanswered",
        None if row["state"] == auth::PENDING && ended(row).is_none_or(|e| e > now) => "pending",
        None => "other",
    }
}

pub(super) fn report(rows: &[Value], now: util::Moment) -> Value {
    let mut groups: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for row in rows {
        let (Some(op), Some(at)) = (operation(row), opened(row)) else {
            continue;
        };
        if at <= now {
            groups.entry(op.key).or_default().push(row);
        }
    }
    // One order for every reader: a chain runs by when its filings opened,
    // ties broken by id — however the ledger happened to list them. The
    // prior of a re-filing is then always the latest earlier filing.
    for group in groups.values_mut() {
        group.sort_by(|a, b| {
            opened(a)
                .cmp(&opened(b))
                .then_with(|| field(a, "id").cmp(field(b, "id")))
        });
    }
    let (mut first, mut refiled, mut prompted_first, mut prompted_refiled) = (0, 0, 0, 0);
    let mut seen = AtRefiling::default();
    let mut refiled_outcome = Outcome::default();
    let mut heads = Heads::default();
    let mut differing = 0;
    let mut by_kind: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut decisions: Vec<(util::Moment, String, String)> = Vec::new();
    // What one reply settled together with a first ask: a copy answered in
    // that same second, on the same words, is no second decision.
    let mut settled_with_first: Vec<(util::Moment, String, String)> = Vec::new();
    let mut chained: BTreeSet<String> = BTreeSet::new();
    for row in rows {
        let Some(op) = operation(row) else { continue };
        let Some(at) = opened(row) else {
            continue;
        };
        if at > now {
            continue;
        }
        let Some(prior) = groups[&op.key]
            .iter()
            .rfind(|r| opened(r).is_some_and(|o| o < at))
        else {
            first += 1;
            prompted_first += usize::from(row["notified"] == true);
            if let Some(end) = ended(row) {
                settled_with_first.push((end, op.key.clone(), scope(row).to_string()));
            }
            continue;
        };
        refiled += 1;
        prompted_refiled += usize::from(row["notified"] == true);
        chained.insert(op.key.clone());
        // The kind of operation: what the reader that recognised it said.
        *by_kind.entry(op.kind).or_default() += 1;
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
        // The human decisions spent on a re-filing: an answer of either
        // word is one; a copy one reply settled with the first ask is not
        // another.
        if label(row).is_some() {
            let stamp = (
                ended(row).unwrap_or(at),
                op.key.clone(),
                scope(row).to_string(),
            );
            if !settled_with_first.contains(&stamp) {
                decisions.push(stamp);
            }
        }
        match (merge(prior, scope(prior)), merge(row, scope(row))) {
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
    // Filings opened in the same second: the chain's order among them is
    // the ids', not the clock's.
    let same_second_ties = groups
        .values()
        .filter(|g| g.windows(2).any(|w| opened(w[0]) == opened(w[1])))
        .count();
    json!({
        "schema":"harness.auth.chains/v1",
        "chains": chained.len(),
        "requests": first + refiled,
        "first_asks": first,
        "refiled": refiled,
        "prompted_first_asks": prompted_first,
        "prompted_refiled": prompted_refiled,
        "refiled_by_kind": by_kind,
        "at_refiling": seen,
        "refiled_outcome": refiled_outcome,
        "heads": heads,
        "repeat_decisions": decisions.len(),
        "differing_answer_pairs": differing,
        "same_second_ties": same_second_ties,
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
    fn key(row: &Value) -> Option<String> {
        operation(row).map(|op| op.key)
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
        // A merge posted through the API is the same pull request.
        let posted = row(
            "f",
            "2027-01-01T04:00:00Z",
            "shared-change#1111111111",
            "gh api -X PUT repos/acme/shop/pulls/12/merge -f merge_method=squash",
        );
        assert!(merge(&posted, scope(&posted))
            .is_some_and(|(repo, number, _)| repo == "acme/shop" && number == 12));
        // Words that are not ASCII, a carriage return and an empty command are read, never cut.
        for odd in [
            "gh pr merge 12 --repo acme/shop --squash --body \"合并：ok\"\r",
            "gh pr merge 12 --repo acme/商店 --squash",
            "gh pr merge １２ --repo acme/shop --squash",
            "",
        ] {
            let odd = row("g", "2027-01-01T05:00:00Z", "shared-change#2222222222", odd);
            key(&odd);
        }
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
        let same = row("b", "2027-01-01T01:00:00Z", "release#2", "gh workflow run release.yml --repo acme/shop -f commit=1111111111111111111111111111111111111111 --ref main");
        let next = row("c", "2027-01-01T02:00:00Z", "release#3", "gh workflow run release.yml --repo acme/shop --ref main -f commit=2222222222222222222222222222222222222222");
        assert_eq!(key(&one), key(&same));
        assert_ne!(key(&one), key(&next));
        // One filing names where, the other leaves it to the checkout:
        // unsure whether they are the same run, never joined.
        let unnamed = row("d", "2027-01-01T03:00:00Z", "release#4", "gh workflow run release.yml --ref main -f commit=1111111111111111111111111111111111111111");
        assert_ne!(key(&one), key(&unnamed));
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
        // The engineer's own approval lifetime, so the window is the ledger's.
        let _home = crate::testutil::Home::new("chains-at-refiling");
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
    fn a_dispatch_that_names_no_workflow_or_fields_is_read_and_never_crashes() {
        let bare = row("a", "2027-01-01T00:00:00Z", "release#1", "gh workflow run");
        assert_eq!(dispatch(&bare), None);
        // Nothing was recognised, so the words carry the link instead.
        assert!(key(&bare).is_some());
        let workflow_only = row(
            "b",
            "2027-01-01T00:00:00Z",
            "release#2",
            "gh workflow run wf-a.yml",
        );
        assert_eq!(dispatch(&workflow_only), None);
        assert!(key(&workflow_only).is_some());
        let listed = row("c", "2027-01-01T00:00:00Z", "release#3", "gh workflow list");
        assert_eq!(dispatch(&listed), None);
    }

    #[test]
    fn a_native_approval_spent_in_one_step_is_a_closed_one() {
        let _home = crate::testutil::Home::new("chains-native-spent");
        let asked = row(
            "a",
            "2027-01-01T00:00:00Z",
            "pull-request-merge:acme/shop",
            &format!("{PIN}{A}"),
        );
        // The native gate writes `used` and never a `used` moment: the
        // answer itself is when it was spent, however soon the re-filing.
        let spent_at_once = settled(asked.clone(), "2027-01-01T00:02:00Z", "used", "native");
        assert_eq!(
            at_refiling(&spent_at_once, at("2027-01-01T00:10:00Z")),
            "closed_earlier"
        );
        // A `used` row whose use is stamped for later is still an unused
        // approval at `at`.
        let mut stamped = settled(asked, "2027-01-01T00:02:00Z", "used", "chat");
        stamped["used"] = json!("2027-01-01T01:00:00Z");
        assert_eq!(
            at_refiling(&stamped, at("2027-01-01T00:10:00Z")),
            "approved_unused"
        );
    }

    #[test]
    fn an_unused_approval_is_only_unused_while_the_approval_still_lives() {
        let _home = crate::testutil::Home::new("chains-approval-window");
        let asked = row(
            "a",
            "2027-01-01T00:00:00Z",
            "pull-request-merge:acme/shop",
            &format!("{PIN}{A}"),
        );
        let approved = settled(asked.clone(), "2027-01-01T00:10:00Z", "expired", "tty");
        // An ordinary approval lives four hours here: unused at fifty
        // minutes, closed at five hours.
        assert_eq!(
            at_refiling(&approved, at("2027-01-01T01:00:00Z")),
            "approved_unused"
        );
        assert_eq!(
            at_refiling(&approved, at("2027-01-01T05:00:00Z")),
            "closed_earlier"
        );
        // A red line's approval lives half an hour.
        let mut red = settled(asked, "2027-01-01T00:10:00Z", "expired", "tty");
        red["level"] = json!("red");
        assert_eq!(
            at_refiling(&red, at("2027-01-01T00:30:00Z")),
            "approved_unused"
        );
        assert_eq!(
            at_refiling(&red, at("2027-01-01T01:00:00Z")),
            "closed_earlier"
        );
    }

    #[test]
    fn a_taken_back_approval_is_not_a_withdrawal_without_an_answer() {
        let asked = row(
            "a",
            "2027-01-01T00:00:00Z",
            "pull-request-merge:acme/shop",
            &format!("{PIN}{A}"),
        );
        // A requester can only take back an answered request; the record of
        // who answered stays on the row.
        let mut taken_back = settled(asked.clone(), "2027-01-01T00:05:00Z", "withdrawn", "asker");
        taken_back["by"] = json!("unverified");
        assert_eq!(
            at_refiling(&taken_back, at("2027-01-01T00:10:00Z")),
            "closed_earlier"
        );
        let mut settled_once = settled(asked, "2027-01-01T00:05:00Z", "withdrawn", "asker");
        settled_once["once"] = json!(true);
        assert_eq!(
            at_refiling(&settled_once, at("2027-01-01T00:10:00Z")),
            "closed_earlier"
        );
    }

    #[test]
    fn a_refusal_reconsidered_later_was_known_when_it_was_known() {
        let mut prior = settled(
            row(
                "a",
                "2027-01-01T00:00:00Z",
                "pull-request-merge:acme/shop",
                &format!("{PIN}{A}"),
            ),
            "2027-01-01T02:00:00Z",
            "approved",
            "tty",
        );
        prior["prior_denial"] = json!({
            "decided":"2027-01-01T00:10:00Z","state":"denied","via":"tty","implicit_denial":false
        });
        // The reconsideration of 02:00 had not happened at 01:00, but the
        // refusal of 00:10 had.
        assert_eq!(
            at_refiling(&prior, at("2027-01-01T01:00:00Z")),
            "after_refusal"
        );
        // Before the refusal nothing was known.
        assert_eq!(at_refiling(&prior, at("2027-01-01T00:05:00Z")), "pending");
        // After both, the refusal is what the row stands for.
        assert_eq!(
            at_refiling(&prior, at("2027-01-01T03:00:00Z")),
            "after_refusal"
        );
    }

    #[test]
    fn a_push_is_read_through_global_options_urls_and_its_own_modes() {
        let plain = row(
            "a",
            "2027-01-01T00:00:00Z",
            "proj#1",
            "git push origin feat/x",
        );
        let global = row(
            "b",
            "2027-01-01T00:00:00Z",
            "proj#2",
            "git -C /repo push origin feat/x",
        );
        let configured = row(
            "c",
            "2027-01-01T00:00:00Z",
            "proj#3",
            "git -c core.hooksPath=/x push origin feat/x",
        );
        let pager = row(
            "d",
            "2027-01-01T00:00:00Z",
            "proj#4",
            "git --no-pager push origin feat/x",
        );
        assert_eq!(key(&plain), key(&global));
        assert_eq!(key(&plain), key(&configured));
        assert_eq!(key(&plain), key(&pager));
        let url = row(
            "e",
            "2027-01-01T00:00:00Z",
            "proj#5",
            "git push https://github.com/acme/shop.git main",
        );
        let by_flag = row(
            "f",
            "2027-01-01T00:00:00Z",
            "proj#6",
            "git push --repo=https://github.com/acme/shop.git main",
        );
        let scp = row(
            "g",
            "2027-01-01T00:00:00Z",
            "proj#7",
            "git push git@github.com:acme/shop.git main",
        );
        let scp_again = row(
            "h",
            "2027-01-01T00:00:00Z",
            "proj#8",
            "git push git@github.com:acme/shop.git main",
        );
        // A URL or SCP spelling is read as the remote, with the branch the
        // branch — and the same spelling joins itself.
        assert_eq!(operation(&url).unwrap().kind, "push");
        assert_eq!(operation(&scp).unwrap().kind, "push");
        assert_eq!(key(&url), key(&by_flag));
        assert_eq!(key(&scp), key(&scp_again));
        // A forced update joins a forced update, never the ordinary push.
        let forced = row(
            "i",
            "2027-01-01T00:00:00Z",
            "proj#9",
            "git push --force origin feat/x",
        );
        let short = row(
            "j",
            "2027-01-01T00:00:00Z",
            "proj#10",
            "git push -f origin feat/x",
        );
        let plus = row(
            "k",
            "2027-01-01T00:00:00Z",
            "proj#11",
            "git push origin +feat/x",
        );
        assert_eq!(operation(&forced).unwrap().kind, "push");
        assert_eq!(key(&forced), key(&short));
        assert_eq!(key(&forced), key(&plus));
        assert_ne!(key(&forced), key(&plain));
        // Nor does a deletion.
        let deleted = row(
            "l",
            "2027-01-01T00:00:00Z",
            "proj#12",
            "git push origin :feat/x",
        );
        let by_delete = row(
            "m",
            "2027-01-01T00:00:00Z",
            "proj#13",
            "git push --delete origin feat/x",
        );
        assert_eq!(key(&deleted), key(&by_delete));
        assert_ne!(key(&deleted), key(&plain));
    }

    #[test]
    fn a_merge_skips_the_words_around_the_number_and_never_joins_another_repository() {
        let one = row(
            "a",
            "2027-01-01T00:00:00Z",
            "pull-request-merge:acme/shop",
            &format!("{PIN}{A}"),
        );
        // Prose in a flag is not a pull request number.
        let prose = row(
            "b",
            "2027-01-01T00:00:00Z",
            "pull-request-merge:acme/shop",
            &format!("gh pr merge --squash -b 12 -t 34 12 -R acme/shop --match-head-commit {A}"),
        );
        assert_eq!(key(&one), key(&prose));
        let attached = row(
            "c",
            "2027-01-01T00:00:00Z",
            "pull-request-merge:acme/shop",
            &format!("gh pr merge 12 --repo=acme/shop --match-head-commit={A}"),
        );
        assert_eq!(key(&one), key(&attached));
        let short_repo = row(
            "d",
            "2027-01-01T00:00:00Z",
            "pull-request-merge:acme/shop",
            "gh pr merge 12 -Racme/shop --squash",
        );
        assert_eq!(key(&one), key(&short_repo));
        // No repository in the command: the scope's stands in.
        let from_scope = row(
            "e",
            "2027-01-01T00:00:00Z",
            "pull-request-merge:acme/shop",
            "gh pr merge 12 --squash",
        );
        assert_eq!(key(&one), key(&from_scope));
        let elsewhere = row(
            "f",
            "2027-01-01T00:00:00Z",
            "pull-request-merge:other/repo",
            "gh pr merge 12 --squash",
        );
        assert_ne!(key(&from_scope), key(&elsewhere));
        // An explicit repository beats the scope's, and another repository
        // never joins by the number alone.
        let clashing = row(
            "g",
            "2027-01-01T00:00:00Z",
            "pull-request-merge:acme/shop",
            "gh pr merge 12 --repo other/repo",
        );
        assert_ne!(key(&one), key(&clashing));
    }

    #[test]
    fn a_dispatch_reads_flags_before_the_workflow_and_attached_fields() {
        let plain = row(
            "a",
            "2027-01-01T00:00:00Z",
            "release#1",
            "gh workflow run -R acme/shop wf-a.yml --ref main -f x=1",
        );
        let reordered = row(
            "b",
            "2027-01-01T00:00:00Z",
            "release#2",
            "gh workflow run wf-a.yml -f x=1 -R acme/shop --ref main",
        );
        let attached = row(
            "c",
            "2027-01-01T00:00:00Z",
            "release#3",
            "gh workflow run -Racme/shop -rmain --raw-field=x=1 wf-a.yml",
        );
        assert_eq!(key(&plain), key(&reordered));
        assert_eq!(key(&plain), key(&attached));
        let other_input = row(
            "d",
            "2027-01-01T00:00:00Z",
            "release#4",
            "gh workflow run -R acme/shop wf-a.yml --ref main -F x=2",
        );
        assert_ne!(key(&plain), key(&other_input));
        let elsewhere = row(
            "e",
            "2027-01-01T00:00:00Z",
            "release#5",
            "gh workflow run -R other/shop wf-a.yml --ref main -f x=1",
        );
        assert_ne!(key(&plain), key(&elsewhere));
    }

    #[test]
    fn the_report_orders_a_chain_by_its_opening_and_never_disagrees_with_itself() {
        let _home = crate::testutil::Home::new("chains-order");
        let now = at("2027-01-05T00:00:00Z");
        let early = settled(
            row("a", "2027-01-01T00:00:00Z", "contract#7f63a39d1139", ""),
            "",
            "pending",
            "",
        );
        let middle = settled(
            row("b", "2027-01-01T01:00:00Z", "contract#7f63a39d1139", ""),
            "2027-01-01T01:20:00Z",
            "expired",
            "tty",
        );
        let late = settled(
            row("c", "2027-01-01T02:00:00Z", "contract#7f63a39d1139", ""),
            "",
            "pending",
            "",
        );
        // Delivered out of order (`early` last): the prior of `late` is
        // still the latest earlier filing, the one that was answered.
        let linked = report(&[middle, late, early], now);
        assert_eq!(linked["chains"], 1);
        assert_eq!(linked["first_asks"], 1);
        assert_eq!(linked["refiled"], 2);
        assert_eq!(linked["at_refiling"]["approved_unused"], 1);
        assert_eq!(linked["at_refiling"]["pending"], 1);
        assert_eq!(linked["same_second_ties"], 0);
        // Two filings opened in the same second: no earlier one to link, so
        // `chains` and `refiled` agree that nothing was re-filed.
        let tie_first = row("d", "2027-01-02T00:00:00Z", "contract#7f63a39d1139", "");
        let tie_second = row("e", "2027-01-02T00:00:00Z", "contract#7f63a39d1139", "");
        let tied = report(&[tie_second, tie_first], now);
        assert_eq!(tied["chains"], 0);
        assert_eq!(tied["refiled"], 0);
        assert_eq!(tied["first_asks"], 2);
        assert_eq!(tied["same_second_ties"], 1);
    }

    #[test]
    fn a_refusal_of_a_refiling_is_a_human_decision_too() {
        let _home = crate::testutil::Home::new("chains-refusal-decision");
        let now = at("2027-01-05T00:00:00Z");
        let first = settled(
            row("a", "2027-01-01T00:00:00Z", "contract#7f63a39d1139", ""),
            "2027-01-01T00:10:00Z",
            "expired",
            "tty",
        );
        let mut second = settled(
            row("b", "2027-01-01T01:00:00Z", "contract#7f63a39d1139", ""),
            "2027-01-01T01:10:00Z",
            "denied",
            "chat",
        );
        second["implicit_denial"] = json!(false);
        let report = report(&[first, second], now);
        assert_eq!(report["repeat_decisions"], 1);
        assert_eq!(report["refiled_outcome"]["answered_again"], 1);
        assert_eq!(report["differing_answer_pairs"], 1);
    }

    #[test]
    fn one_reply_that_settles_a_copy_with_the_first_ask_is_one_decision() {
        let now = at("2027-01-05T00:00:00Z");
        let first = settled(
            row("a", "2027-01-01T00:00:00Z", "contract#7f63a39d1139", ""),
            "2027-01-01T01:00:00Z",
            "used",
            "tty",
        );
        let copy = settled(
            row("b", "2027-01-01T00:30:00Z", "contract#7f63a39d1139", ""),
            "2027-01-01T01:00:00Z",
            "used",
            "tty",
        );
        // The same words, answered in the same second: one reply, one
        // decision.
        let together = report(&[first.clone(), copy], now);
        assert_eq!(together["repeat_decisions"], 0);
        let own = settled(
            row("c", "2027-01-01T02:00:00Z", "contract#7f63a39d1139", ""),
            "2027-01-01T02:30:00Z",
            "used",
            "tty",
        );
        let apart = report(&[first, own], now);
        assert_eq!(apart["repeat_decisions"], 1);
    }

    #[test]
    fn a_reconsidered_refiling_is_classified_by_its_current_answer() {
        let _home = crate::testutil::Home::new("chains-reconsidered");
        let now = at("2027-01-05T00:00:00Z");
        let first = settled(
            row("a", "2027-01-01T00:00:00Z", "contract#7f63a39d1139", ""),
            "2027-01-01T00:10:00Z",
            "expired",
            "tty",
        );
        // Refused, then reconsidered into an approval the human chose: one answered filing.
        let mut second = settled(
            row("b", "2027-01-01T01:00:00Z", "contract#7f63a39d1139", ""),
            "2027-01-01T02:00:00Z",
            "approved",
            "chat",
        );
        second["prior_denial"] = json!({
            "decided":"2027-01-01T01:10:00Z","state":"denied","via":"chat"
        });
        let first_report = report(&[first.clone(), second.clone()], now);
        assert_eq!(first_report["refiled_outcome"]["answered_again"], 1);
        assert_eq!(first_report["refiled_outcome"]["other"], 0);
        assert_eq!(first_report["repeat_decisions"], 1);
        // The filing that comes after it comes after a refusal the human chose.
        let third = settled(
            row("c", "2027-01-01T03:00:00Z", "contract#7f63a39d1139", ""),
            "2027-01-01T04:00:00Z",
            "expired",
            "tty",
        );
        let second_report = report(&[first, second, third], now);
        assert_eq!(second_report["at_refiling"]["after_refusal"], 1);
    }

    #[test]
    fn a_keyboard_default_reconsidered_is_no_refusal_to_the_filing_that_comes_after() {
        let _home = crate::testutil::Home::new("chains-reconsidered-keyboard");
        let now = at("2027-01-05T00:00:00Z");
        let first = settled(
            row("a", "2027-01-01T00:00:00Z", "contract#7f63a39d1139", ""),
            "2027-01-01T00:10:00Z",
            "expired",
            "tty",
        );
        // Nobody was at the keyboard, and the filing was reconsidered into a yes: what the
        // next filing comes after is a closed one, not a refusal.
        let mut second = settled(
            row("b", "2027-01-01T01:00:00Z", "contract#7f63a39d1139", ""),
            "2027-01-01T02:00:00Z",
            "approved",
            "chat",
        );
        second["prior_denial"] = json!({
            "decided":"2027-01-01T01:10:00Z","state":"denied","via":"tty","implicit_denial":true
        });
        let third = settled(
            row("c", "2027-01-01T05:00:00Z", "contract#7f63a39d1139", ""),
            "2027-01-01T06:00:00Z",
            "expired",
            "tty",
        );
        let report = report(&[first, second, third], now);
        assert_eq!(report["at_refiling"]["after_refusal"], 0);
        assert_eq!(report["at_refiling"]["closed_earlier"], 1, "{report}");
    }

    #[test]
    fn the_kind_of_an_operation_is_what_recognised_it_never_the_key_split() {
        let merge_row = row(
            "a",
            "2027-01-01T00:00:00Z",
            "pull-request-merge:acme/shop",
            &format!("{PIN}{A}"),
        );
        assert_eq!(operation(&merge_row).unwrap().kind, "pull-request-merge");
        let push_row = row(
            "b",
            "2027-01-01T00:00:00Z",
            "proj#1",
            "git push origin feat/x",
        );
        assert_eq!(operation(&push_row).unwrap().kind, "push");
        let dispatch_row = row(
            "c",
            "2027-01-01T00:00:00Z",
            "release#1",
            "gh workflow run wf-a.yml -f x=1",
        );
        assert_eq!(operation(&dispatch_row).unwrap().kind, "dispatch");
        // An arbitrary scope label is not a kind of operation.
        let labelled = row(
            "d",
            "2027-01-01T00:00:00Z",
            "docs#x",
            "vercel deploy --prod",
        );
        assert_eq!(operation(&labelled).unwrap().kind, "tripwire");
        // Nor is a URL split into one.
        let url_labelled = row("e", "2027-01-01T00:00:00Z", "https://example.com#x", "");
        assert_eq!(operation(&url_labelled).unwrap().kind, "tripwire");
        // A contract question keeps its kind.
        let mut contract = row("f", "2027-01-01T00:00:00Z", "contract#7f63a39d1139", "");
        contract["origin"] = json!("contract");
        assert_eq!(operation(&contract).unwrap().kind, "contract");
    }

    #[test]
    fn the_report_counts_what_was_prompted_and_what_was_answered_twice() {
        let _home = crate::testutil::Home::new("chains-prompted");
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
