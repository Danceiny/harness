//! What stays behind when a task moves to another checkout: what counted as its change where it was, or was done
//! in either checkout since it began, and does not count where it is now.
//!
//! Whoever moves the task has to answer for what is named here. So a thing is named unless git says it is
//! somebody else's: a commit that is on the default branch, and that the log of the checkout shows coming in.
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::{below, branch_of, branch_ref, plain, short, stands, trunk, Measure, NAMED};
use crate::paths::{self, Project};
use crate::tasks::{self, Baseline, Task};
use crate::{evidence, util};

#[derive(Default)]
pub(super) struct Behind {
    /// What may be this task's own: first what nobody can tell any more, then commits.
    pub left: Vec<String>,
    /// Files nobody committed.
    pub files: Vec<String>,
    /// Commits that came in from elsewhere and are on the default branch: other people's.
    pub others: usize,
    /// The repositories, by their path below the root, that some of this is from.
    pub touched: BTreeSet<String>,
    /// Repositories the task was checked in too, and that the new checkout does not have.
    pub absent: Vec<String>,
}

/// `now` is what the task is measured from in the checkout at `root`, and `trunk` the default branch that says so.
pub(super) fn behind(task: &Task, root: &Path, now: &Measure, trunk: &str) -> Behind {
    let mut out = Behind::default();
    let from = Path::new(&task.root);
    let mut known = task.baselines.clone();
    if !known.iter().any(|known| known.path.is_empty()) {
        // A root below the top of its repository has no baseline of its own, only the task's start.
        known.push(Baseline {
            head: task.base.clone(),
            branch: task.branch.clone(),
            ..Baseline::default()
        });
    }
    let was = trunk_until_now(task);
    if let Some(was) = was
        .as_ref()
        .filter(|was| !trunk.is_empty() && *was != trunk)
    {
        out.left.push(format!(
            "what is on {trunk}, the default branch here, and not on {was}, which was that until now"
        ));
        out.touched.insert(String::new());
    }
    // The new checkout may itself lie in a directory of the old one.
    let is_here = |path: &str| !path.is_empty() && util::realpath(&from.join(path)) == root;
    for old in known.iter().filter(|old| !is_here(&old.path)) {
        let before = out.left.len() + out.files.len();
        let path = old.path.as_str();
        let there = Some(below(from, path)).filter(|_| stands(task, path));
        let here =
            Some(below(root, path)).filter(|here| path.is_empty() || tasks::is_repo_root(here));
        match &there {
            // Measured again where it is: nothing was left.
            Some(there) if here.as_deref().is_some_and(|here| is_same(there, here)) => {}
            Some(there) => match files_left(there, here.as_deref(), path) {
                Some(files) => out.files.extend(files),
                None => out.left.push(format!(
                    "what is not committed in {}, which git cannot tell",
                    there.display()
                )),
            },
            None => out.left.push(format!(
                "{} is gone, with anything that was not committed there",
                below(from, path).display()
            )),
        }
        let new = now.baselines.iter().find(|new| new.path == path);
        let start = match new {
            Some(new) => new.head.as_str(),
            None if path.is_empty() => now.base.as_str(),
            None => "",
        };
        let sides = Sides {
            old,
            there: there.as_deref(),
            here: here.as_deref(),
            start,
        };
        commits_left(
            &mut out,
            task,
            &sides,
            was.as_deref().filter(|_| path.is_empty()),
        );
        if here.is_none() {
            out.absent.push(old.path.clone());
        }
        if out.left.len() + out.files.len() > before {
            out.touched.insert(old.path.clone());
        }
    }
    for path in tasks::repo_paths(from) {
        // With no start on record, all of it counted.
        if !known.iter().any(|known| known.path == path) && !is_here(&path) {
            out.left.push(format!(
                "{path}, a repository that was not there when the task began"
            ));
            out.touched.insert(path);
        }
    }
    out
}

/// Whether two paths are one directory.
fn is_same(one: &Path, other: &Path) -> bool {
    util::realpath(one) == util::realpath(other)
}

/// The default branch the task's work was held against so far.
fn trunk_until_now(task: &Task) -> Option<String> {
    let moves = task.moves.iter().rev().map(|one| &one.trunk);
    let known = moves.into_iter().find(|trunk| !trunk.is_empty()).cloned();
    known.or_else(|| {
        let from = Path::new(&task.root);
        let trunk = if stands(task, "") { trunk(from) } else { None };
        trunk.map(|name| plain(&name).to_string())
    })
}

// --- files ---------------------------------------------------------------------------------------------------

/// The files nobody committed in `repo` that `here`, its place in the new checkout, does not hold just so. None
/// when git cannot tell.
fn files_left(repo: &Path, here: Option<&Path>, path: &str) -> Option<Vec<String>> {
    let files = tasks::uncommitted(repo)?;
    let place = paths::place(repo);
    let another = |inside: PathBuf| inside.join(".git").exists() && paths::place(&inside) == place;
    // git names a file from the top of its repository, and the task's root may lie below that.
    let top = |dir: &Path| util::git_toplevel(dir).unwrap_or_else(|| dir.to_path_buf());
    let (repo, here) = (top(repo), here.map(top));
    let held = |file: &String| {
        let here = here.as_ref();
        here.is_some_and(|here| same(&repo.join(file), &here.join(file)))
    };
    let left = files
        .into_iter()
        // Another checkout of the repository, in a directory of this one, is nobody's change.
        .filter(|file| !another(repo.join(file)) && !held(file));
    let named = left.map(|file| match path {
        "" => format!("{file} (not committed)"),
        path => format!("{path}/{file} (not committed)"),
    });
    Some(named.collect())
}

/// Whether two files hold the same, or neither is there.
fn same(one: &Path, other: &Path) -> bool {
    match (one.symlink_metadata(), other.symlink_metadata()) {
        (Err(_), Err(_)) => true,
        (Ok(left), Ok(right)) if left.is_file() && right.is_file() && left.len() == right.len() => {
            fs::read(one).is_ok_and(|text| fs::read(other).is_ok_and(|other| other == text))
        }
        _ => false,
    }
}

// --- commits -------------------------------------------------------------------------------------------------

/// One repository in the two checkouts.
struct Sides<'a> {
    old: &'a Baseline,
    /// Where it was. None when that checkout is gone.
    there: Option<&'a Path>,
    /// Where it is in the new checkout. None when that has none.
    here: Option<&'a Path>,
    /// Where the work starts from now on. Empty when all of it counts.
    start: &'a str,
}

/// The commits of one repository that may be the task's own and do not count where it is now. `was` is the default
/// branch the work was held against so far.
fn commits_left(out: &mut Behind, task: &Task, sides: &Sides, was: Option<&str>) {
    let (old, start) = (sides.old, sides.start);
    // A checkout that is gone leaves the branch the task was on.
    let Some(at) = sides.there.or(sides.here) else {
        return;
    };
    let tip = match sides.there {
        Some(repo) => util::git_head(repo),
        None => branch_ref(at, &format!("refs/heads/{}", old.branch)).unwrap_or_default(),
    };
    let Some(counted) = reach(at, &[&tip], &[&old.head]) else {
        out.left.push(format!(
            "what was committed in {} since {}, which git cannot tell",
            at.display(),
            short(&old.head)
        ));
        return;
    };
    let still = |here: &Path| reach(here, &[&util::git_head(here)], &[start]);
    let still = sides.here.and_then(still).into_iter().flatten();
    let still: BTreeSet<String> = still.collect();

    // What nobody landed counts as its own, whoever made it.
    let trunk = was
        .and_then(|was| branch_ref(at, was))
        .or_else(|| trunk(at));
    let open = trunk
        .as_deref()
        .and_then(|trunk| reach(at, &[&tip], &[&old.head, trunk]));
    let mut own: BTreeSet<String> = open
        .unwrap_or_else(|| counted.clone())
        .into_iter()
        .collect();
    let mut seen = vec![(at, counted.clone())];

    // So does what was made in one of the two since the task began, merged or not, and on a branch that was left
    // since. Squashed, the default branch has the change and not the commit, and nothing else says whose it was.
    let time = |at: &str| util::parse_iso(at).map_or(0, |at| at.timestamp());
    let began = time(&task.created);
    let bound = tasks::is_fork(task) || old.head.is_empty();
    let came = task.moves.last().map_or(began, |last| time(&last.at));
    let stood = if task.moves.is_empty() {
        old.head.as_str()
    } else {
        ""
    };
    let another = |here: &&Path| !sides.there.is_some_and(|there| is_same(there, here));
    let logs = [
        sides
            .there
            .map(|repo| (repo, (!bound).then_some(came), stood)),
        sides.here.filter(another).map(|repo| (repo, None, "")),
    ];
    for (repo, came, stood) in logs.into_iter().flatten() {
        let head = util::git_head(repo);
        let mut made = made_in(repo, began, came, stood).unwrap_or_else(|| {
            out.left.push(format!(
                "what was done in {} since the task began, which its own log does not say",
                repo.display()
            ));
            reach(repo, &[&head], &[&old.head]).unwrap_or_default()
        });
        if !made.is_empty() {
            if let Some(kept) = on_a_branch(repo, &head, &old.head, trunk.as_deref()) {
                made.retain(|commit| kept.contains(commit));
            }
        }
        own.extend(made.iter().cloned());
        seen.push((repo, made));
    }

    let gone = |commit: &&String| !still.contains(*commit);
    let others = counted.iter().filter(gone);
    out.others += others.filter(|commit| !own.contains(*commit)).count();
    let mut named: BTreeSet<&String> = BTreeSet::new();
    for (repo, commits) in &seen {
        let mine = commits.iter().filter(gone);
        let mut mine: Vec<&String> = mine
            .filter(|commit| own.contains(*commit) && named.insert(*commit))
            .collect();
        let over = sides.here.map(|here| brought_over(here, start, &mine));
        mine.retain(|commit| !over.as_ref().is_some_and(|over| over.contains(*commit)));
        let lines = subjects(repo, &mine);
        out.left
            .extend(lines.into_iter().map(|line| match old.path.as_str() {
                "" => format!("commit {line}"),
                path => format!("commit {line} in {path}"),
            }));
    }
}

/// What the checkout at `root` lacks of the task's work, whose own checkout is gone: commits, and repositories it
/// was checked in too.
pub(super) fn lacking(task: &Task, root: &Path) -> Vec<String> {
    let mut lacking = Vec::new();
    for known in &task.baselines {
        let repo = below(root, &known.path);
        if !tasks::is_repo_root(&repo) {
            lacking.push(format!(
                "{}, a repository it was checked in too",
                known.path
            ));
            continue;
        }
        let tips = tips(task, known, &repo);
        let tips: Vec<&str> = tips.iter().map(String::as_str).collect();
        let without = |but: &str| reach(&repo, &tips, &[&known.head, "HEAD", but]);
        let Some(all) = without("") else {
            lacking.push(format!(
                "what was committed since {}, which git cannot tell",
                short(&known.head)
            ));
            continue;
        };
        if all.is_empty() || tips.iter().all(|tip| holds(&repo, tip)) {
            continue;
        }
        // What others landed can have come in on its branch. Its own is named first, as long as it has not landed.
        let own = trunk(&repo).and_then(|trunk| without(&trunk));
        let named = own.filter(|own| !own.is_empty()).unwrap_or(all);
        let named: Vec<&String> = named.iter().collect();
        let named = subjects(&repo, &named);
        lacking.extend(named.into_iter().map(|line| format!("commit {line}")));
    }
    lacking
}

/// Where the task's work in `repo` ended, as far as anything still says so: at the end of the branch it was on. Where
/// that is gone or has nothing of it, because the work went on under another name, at the commits harness ran
/// something of the task on and that some branch still has.
pub(super) fn tips(task: &Task, known: &Baseline, repo: &Path) -> Vec<String> {
    let since = |tip: &String| reach(repo, &[tip], &[&known.head]);
    let has_some = |tip: &String| since(tip).is_none_or(|since| !since.is_empty());
    if let Some(tip) = branch_of(repo, &known.branch).filter(has_some) {
        return vec![tip];
    }
    let ran = evidence::entries(&Project::new(repo), 0, &task.id);
    let ran: BTreeSet<&str> = ran
        .iter()
        .filter_map(|run| run["head"].as_str())
        .filter(|head| head.len() >= 7)
        .collect();
    let kept = match ran.is_empty() {
        true => None,
        false => on_a_branch(repo, "HEAD", &known.head, None),
    };
    let kept = kept.into_iter().flatten();
    kept.filter(|commit| ran.iter().any(|head| commit.starts_with(head)))
        .collect()
}

/// Whether merging `tip` would change nothing in `repo`: its commits are there, or what they changed is, under other
/// names, as after a squash. A git that cannot try the merge says nothing, and then only the commits count.
fn holds(repo: &Path, tip: &str) -> bool {
    let (code, merged, _) = util::git(repo, &["merge-tree", "--write-tree", "HEAD", tip]);
    code == 0 && util::git_ask(repo, &["rev-parse", "HEAD^{tree}"]).1 == merged
}

/// The commits that `tips` have and `but` have not, the newest first; an empty name is no commit. None when git
/// cannot tell.
fn reach(repo: &Path, tips: &[&str], but: &[&str]) -> Option<Vec<String>> {
    let given = |names: &[&str]| -> Vec<String> {
        let names = names.iter().filter(|name| !name.is_empty());
        names.map(|name| name.to_string()).collect()
    };
    let mut words = given(tips);
    if words.is_empty() {
        return Some(words);
    }
    words.extend(given(but).iter().map(|name| format!("^{name}")));
    super::commits(repo, &words.iter().map(String::as_str).collect::<Vec<_>>())
}

/// The commits since `since` that HEAD, the default branch or another branch has, this repository's or a remote's.
/// None when git cannot tell.
///
/// What an amend or a rebase replaced is on none of them. The remote's branch still has it until the next push, so
/// that one is asked only when the branch is gone here.
fn on_a_branch(
    repo: &Path,
    head: &str,
    since: &str,
    trunk: Option<&str>,
) -> Option<BTreeSet<String>> {
    let every = [
        "for-each-ref",
        "--format=%(refname)",
        "refs/heads",
        "refs/remotes",
    ];
    let (code, out, _) = util::git_ask(repo, &every);
    let ours = out
        .lines()
        .filter_map(|name| name.strip_prefix("refs/heads/"));
    let ours: BTreeSet<&str> = ours.collect();
    let alone = |name: &&str| {
        let remote = name.strip_prefix("refs/remotes/");
        let branch = remote.and_then(|name| name.split_once('/'));
        branch.is_none_or(|(_, branch)| !ours.contains(branch))
    };
    let mut tips: Vec<&str> = out.lines().filter(alone).collect();
    tips.extend([head, trunk.unwrap_or_default()]);
    let found = reach(repo, &tips, &[since]).filter(|_| code == 0)?;
    Some(found.into_iter().collect())
}

/// Those of `commits` whose change counts in `here` all the same, under another name: cherry-picked, or rebased.
fn brought_over(here: &Path, start: &str, commits: &[&String]) -> BTreeSet<String> {
    // Past what the record names, a reason is due anyway.
    let few = commits.split_first().filter(|(_, more)| more.len() < NAMED);
    let Some((first, more)) = few else {
        return BTreeSet::new();
    };
    let mut words = ["rev-list", "--cherry-mark", "--right-only", "--no-merges"]
        .map(String::from)
        .to_vec();
    words.push(format!("HEAD...{first}"));
    words.extend(more.iter().map(|commit| commit.to_string()));
    if !start.is_empty() {
        words.push(format!("^{start}"));
    }
    words.push("--".to_string());
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (_, out, _) = util::git_ask(here, &words);
    let equal = out.lines().filter_map(|line| line.strip_prefix('='));
    equal.map(String::from).collect()
}

/// Each commit by its short name and subject.
fn subjects(repo: &Path, commits: &[&String]) -> Vec<String> {
    if commits.is_empty() {
        return Vec::new();
    }
    let mut words = vec![
        "log",
        "--no-walk=unsorted",
        "--no-show-signature",
        "--format=%h %s",
    ];
    // Past what the record names, a count is all that is wanted.
    let (named, rest) = commits.split_at(commits.len().min(NAMED + 1));
    words.extend(named.iter().map(|commit| commit.as_str()));
    let (_, out, _) = util::git_ask(repo, &words);
    let mut lines: Vec<String> = out.lines().map(|line| util::one_line(line, 100)).collect();
    lines.extend(rest.iter().map(|commit| short(commit).to_string()));
    lines
}

// --- the log of a checkout -----------------------------------------------------------------------------------

/// One line of the log of HEAD that every checkout keeps for itself: where it went, when, and how.
struct Step {
    commit: String,
    at: i64,
    how: String,
}

/// That log, the newest first. Empty when there is none.
fn steps(repo: &Path) -> Vec<Step> {
    // Asked to show a log that is not there, git shows the branch's: every checkout writes to that one.
    if util::git_ask(repo, &["reflog", "exists", "HEAD"]).0 != 0 {
        return Vec::new();
    }
    let words = [
        "reflog",
        "show",
        "--no-show-signature",
        "--date=unix",
        "--format=%H %gd %gs",
        "HEAD",
        "--",
    ];
    let (_, out, _) = util::git_ask(repo, &words);
    let step = |line: &str| {
        // `<commit> HEAD@{<seconds>} <how>`
        let (commit, rest) = line.split_once(" HEAD@{")?;
        let (at, how) = rest.split_once('}')?;
        Some(Step {
            commit: commit.to_string(),
            at: at.parse().unwrap_or(i64::MAX),
            how: how.trim_start().to_string(),
        })
    };
    out.lines().filter_map(step).collect()
}

/// The commits that came to be in this very checkout since the task `began`, the newest first, as its log tells
/// them from those that came in. None when the log does not go back that far.
///
/// `came` is a day on which the checkout was there already. Without one it may be younger than the task, and its log
/// has to begin with it. `stood` is the commit it was on when the task began in it.
fn made_in(repo: &Path, began: i64, came: Option<i64>, stood: &str) -> Option<Vec<String>> {
    let mut steps = steps(repo);
    let first = steps.last()?;
    let (unnamed, old_enough) = (first.how.is_empty(), first.at <= came.unwrap_or(began));
    let births = [
        "reset: moving to HEAD",
        "clone: from ",
        "commit (initial): ",
    ];
    let born = unnamed || births.iter().any(|birth| first.how.starts_with(birth));
    // Cut short, or of a worktree put where another one was, it does not say what was done before.
    if !old_enough && (came.is_some() || !born) {
        return None;
    }
    if unnamed {
        steps.pop();
    }
    let since = steps.iter().rposition(|step| step.at >= began);
    let since = since.map_or(0, |oldest| oldest + 1);
    // A commit can carry an earlier date than the day it was made. Where the checkout stood then says so.
    let earlier = steps[since..].iter().position(|step| step.commit == stood);
    let made = steps[..since + earlier.unwrap_or(0)].iter();
    let made = made.filter(|step| !came_in(&step.how));
    Some(made.map(|step| step.commit.clone()).collect())
}

/// Whether the log says of a commit that it was made elsewhere, and that HEAD only went there. Words it does not
/// know say nothing of the kind: every tool can write its own.
fn came_in(how: &str) -> bool {
    let starts = |words: &[&str]| words.iter().any(|word| how.starts_with(word));
    // `pull --rebase <address> (pick): <subject>`: the address and the subject can hold anything.
    let step = |name: &str| how.contains(&format!(" ({name}): "));
    let makes = ["pick", "reword", "edit", "squash", "fixup", "continue"];
    starts(&[
        "checkout: moving from ",
        "reset: moving to ",
        "clone: from ",
        "Branch: renamed ",
    ]) || starts(&["merge ", "pull", "rebase"])
        && !makes.into_iter().any(step)
        && (how.ends_with(": Fast-forward") || ["start", "finish", "abort"].into_iter().any(step))
}

#[cfg(test)]
mod tests {
    use super::super::tests::Lab;
    use super::super::{here, measured};
    use super::*;

    impl Lab {
        /// What stays behind when `task` moves to `to`: by name, without the ids of the commits, and by count.
        pub(in crate::moves) fn left(&self, task: &Task, to: &Path) -> (Vec<String>, usize) {
            let (now, trunk) = measured(task, to).unwrap();
            let behind = behind(task, to, &now, &trunk);
            let plain = |line: String| match line.strip_prefix("commit ") {
                Some(commit) => format!("commit {}", commit.split_once(' ').unwrap().1),
                None => line,
            };
            let left = behind.left.into_iter().chain(behind.files);
            let mut left: Vec<String> = left.map(plain).collect();
            left.sort();
            (left, behind.others)
        }
    }

    fn lines(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn unsaid(checkout: &Path) -> String {
        format!(
            "what was done in {} since the task began, which its own log does not say",
            checkout.display()
        )
    }

    /// `task` as if it were made an hour from now.
    fn later(task: &Task) -> Task {
        Task {
            created: util::iso(util::now() + chrono::TimeDelta::hours(1)),
            ..task.clone()
        }
    }

    #[test]
    fn what_may_be_the_tasks_own_is_named_and_what_others_landed_is_counted() {
        let lab = Lab::new();
        let main = lab.at.join("main");
        let task = lab.task(&main);
        lab.git("", "clone -q remote.git other");
        lab.commit("other", "theirs");
        lab.git("other", "push -q");
        // Made in the old checkout, carried over what others landed, and pushed.
        lab.commit("main", "made-there");
        lab.git("main", "pull -q --rebase origin main");
        lab.git("main", "push -q");
        // Made in the new one and taken in without a merge that would say so.
        let feat = lab.worktree("feat", "feat");
        lab.commit("feat", "made-here");
        lab.git("main", "merge -q --ff-only feat");
        lab.git("main", "push -q");

        assert_eq!(
            lab.left(&task, &feat),
            (lines(&["commit made-here", "commit made-there"]), 1)
        );
        // The new checkout may have done it for another task, before this one began. Where the old one stood when
        // it began is known.
        assert_eq!(
            lab.left(&later(&task), &feat),
            (lines(&["commit made-there"]), 2)
        );

        // Files nobody committed: not what the new checkout holds just so, nor another checkout.
        fs::write(main.join("draft"), "one").unwrap();
        fs::write(main.join("both"), "one").unwrap();
        fs::write(feat.join("both"), "one").unwrap();
        fs::write(main.join("theirs"), "changed").unwrap();
        fs::remove_file(main.join("a")).unwrap();
        lab.worktree("main/inside", "inside");
        lab.git("main", "clone -q ../remote.git stranger");
        let named = [
            "a (not committed)",
            "commit made-here",
            "commit made-there",
            "draft (not committed)",
            "inside, a repository that was not there when the task began",
            "stranger, a repository that was not there when the task began",
            "stranger/ (not committed)",
            "theirs (not committed)",
        ];
        assert_eq!(lab.left(&task, &feat), (lines(&named), 1));

        // With no log to tell who made what, what others landed is named as well.
        for log in ["logs/HEAD", "worktrees/feat/logs/HEAD"] {
            fs::remove_file(main.join(".git").join(log)).unwrap();
        }
        let (left, others) = lab.left(&task, &feat);
        for line in [unsaid(&main), unsaid(&feat), "commit theirs".to_string()] {
            assert!(left.contains(&line), "{line}: {left:?}");
        }
        assert_eq!(others, 0);
    }

    #[test]
    fn what_was_made_in_a_checkout_is_named_however_it_was_made() {
        let lab = Lab::new();
        let main = lab.at.join("main");
        let task = lab.task(&main);
        lab.git("", "clone -q remote.git other");
        lab.commit("other", "theirs");
        lab.git("other", "push -q");
        // Carried over what others landed, from an address with a colon in it.
        lab.commit("main", "carried");
        let remote = lab.at.join("remote.git");
        let pull = format!("pull -q --rebase file://{} main", remote.display());
        lab.git("main", &pull);
        // In a merge, which can hold more than its two sides did.
        lab.git("main", "switch -q -c side");
        lab.commit("main", "side");
        lab.git("main", "switch -q main");
        lab.git("main", "merge -q --no-ff --no-commit side");
        lab.commit("main", "merged-with-more");
        // By a tool that has its own words for the log.
        let tool = lab.git("main", "commit-tree -p HEAD -m by-a-tool HEAD^{tree}");
        lab.git("main", &format!("update-ref -m synced HEAD {tool}"));
        lab.git("main", "push -q");

        let feat = lab.worktree("feat", "feat");
        let named = ["by-a-tool", "carried", "merged-with-more", "side"];
        let named = named.map(|name| format!("commit {name}")).to_vec();
        assert_eq!(lab.left(&task, &feat), (named, 1));
    }

    #[test]
    fn a_commit_dated_before_the_task_is_known_by_where_the_checkout_stood() {
        let mut lab = Lab::new();
        let task = lab.task(&lab.at.join("main"));
        lab.home
            .set_more("GIT_COMMITTER_DATE", "2001-01-01T00:00:00Z");
        lab.commit("main", "backdated");
        lab.home.set_more("GIT_COMMITTER_DATE", "");
        lab.git("main", "push -q");
        let feat = lab.worktree("feat", "feat");
        assert_eq!(lab.left(&task, &feat), (lines(&["commit backdated"]), 0));
    }

    #[test]
    fn only_words_of_the_log_that_say_so_make_a_commit_somebody_elses() {
        for how in [
            "checkout: moving from main to feat",
            "reset: moving to origin/main",
            "clone: from file:///x/r.git",
            "Branch: renamed refs/heads/a to refs/heads/b",
            "merge origin/main: Fast-forward",
            "pull -q --ff-only file:///x/r.git main: Fast-forward",
            "pull -q --rebase file:///x/r.git main (start): checkout 0a1b2c",
            "pull -q --rebase file:///x/r.git main (finish): returning to refs/heads/main",
            "rebase (start): checkout origin/main",
            "rebase (finish): returning to refs/heads/feat",
            "rebase (abort): returning to refs/heads/feat",
        ] {
            assert!(came_in(how), "{how}");
        }
        for how in [
            "",
            "synced",
            "commit: take over x: Fast-forward",
            "commit (initial): one",
            "commit (amend): one",
            "commit (merge): Merge branch 'side'",
            "cherry-pick: one",
            "revert: Revert \"one\"",
            "am: one",
            "merge side: Merge made by the 'ort' strategy.",
            "pull: Merge made by the 'ort' strategy.",
            "pull -q --rebase file:///x/r.git main (pick): one",
            "rebase (pick): keep (start): checkout",
            "rebase (pick): say x: Fast-forward",
            "rebase (continue): one (finish): two",
            "rebase (squash): one",
            "rebase (merge): Merge branch 'side'",
        ] {
            assert!(!came_in(how), "{how}");
        }
    }

    #[test]
    fn a_log_that_was_cut_short_says_nothing_of_what_was_done_before() {
        let mut lab = Lab::new();
        let feat = lab.worktree("feat", "feat");
        let (there, here) = (lab.task(&lab.at.join("main")), lab.task(&feat));
        let hour = util::iso(util::now() + chrono::TimeDelta::hours(1));
        lab.home.set_more("GIT_COMMITTER_DATE", &hour);
        // The worktree the task began in, taken away and put there anew.
        lab.git("main", "worktree remove ../feat");
        lab.git("main", "worktree add -q ../feat feat");
        assert_eq!(lab.left(&here, &feat), (vec![unsaid(&feat)], 0));
        // A task from elsewhere never was in the first one.
        assert_eq!(lab.left(&there, &feat), (Vec::new(), 0));

        lab.git("feat", "reflog expire --expire=now HEAD");
        lab.git("feat", "switch -q -c next");
        for task in [&there, &here] {
            assert_eq!(lab.left(task, &feat), (vec![unsaid(&feat)], 0));
        }
    }

    #[test]
    fn a_checkout_in_a_directory_of_the_old_one_is_not_left_behind() {
        let lab = Lab::new();
        let inside = lab.worktree("main/inside", "inside");
        let task = lab.task(&lab.at.join("main"));
        assert_eq!(task.baselines.len(), 2, "it was there when the task began");
        lab.commit("main/inside", "own");
        fs::write(inside.join("draft"), "half").unwrap();
        assert_eq!(lab.left(&task, &inside), (Vec::new(), 0));
    }

    #[test]
    fn a_branch_that_was_left_still_names_what_was_done_on_it() {
        let lab = Lab::new();
        let main = lab.at.join("main");
        let feat = lab.worktree("feat", "feat");
        let (there, here) = (lab.task(&main), lab.task(&feat));
        lab.commit("feat", "draft");
        lab.git("feat", "commit -q --amend -m own");
        // Squashed elsewhere, the default branch has the change and not the commit.
        lab.git("", "clone -q remote.git other");
        lab.commit("other", "squashed");
        lab.git("other", "push -q");
        lab.git("main", "pull -q");
        lab.git("feat", "switch -q --no-track -c next origin/main");
        for task in [&there, &here] {
            assert_eq!(lab.left(task, &feat), (lines(&["commit own"]), 1));
        }
        assert_eq!(lab.left(&later(&there), &feat), (Vec::new(), 1));

        // Nor does it help to call another branch the default one.
        lab.git("feat", "switch -q feat");
        lab.git("feat", "push -q origin feat:decoy");
        fs::create_dir_all(feat.join(".harness")).unwrap();
        let settings = "[project]\nid = \"demo\"\nbase = \"decoy\"\n";
        fs::write(feat.join(".harness/project.toml"), settings).unwrap();
        assert_eq!(lab.left(&here, &feat), (lines(&["commit own"]), 0));
        let other =
            "what is on origin/decoy, the default branch here, and not on origin/main, which was \
                     that until now";
        assert_eq!(lab.left(&there, &feat), (lines(&["commit own", other]), 1));
    }

    #[test]
    fn another_default_branch_than_at_the_last_move_takes_a_reason() {
        let lab = Lab::new();
        let feat = lab.worktree("feat", "feat");
        let task = lab.task(&lab.at.join("main"));
        lab.commit("feat", "own");
        let moved = here(&task, &feat, "").unwrap().task;
        assert_eq!(moved.moves[0].trunk, "origin/main");
        lab.git("feat", "push -q origin feat:wip");
        lab.git("feat", "remote set-head origin wip");
        let other = "what is on origin/wip, the default branch here, and not on origin/main, which was that \
                     until now";
        assert_eq!(lab.left(&moved, &feat), (lines(&["commit own", other]), 0));
    }

    #[test]
    fn a_commit_is_named_as_long_as_some_branch_has_it() {
        let lab = Lab::new();
        let feat = lab.worktree("feat", "feat");
        let task = lab.task(&lab.at.join("main"));
        lab.commit("feat", "draft");
        lab.git("feat", "push -q origin feat");
        lab.git("feat", "commit -q --amend -m own");
        lab.git("feat", "switch -q --no-track -c next origin/main");
        let own = || (lines(&["commit own"]), 0);
        // The remote has the draft until the next push: what was replaced here is not named.
        assert_eq!(lab.left(&task, &feat), own());
        lab.git("feat", "push -q -f origin feat");
        lab.git("feat", "branch -q -D feat");
        assert_eq!(
            lab.left(&task, &feat),
            own(),
            "only the remote has the branch"
        );

        // Merged, with the branch gone everywhere. Neither checkout has taken that in.
        lab.git("", "clone -q remote.git other");
        lab.git("other", "merge -q --no-ff -m merged origin/feat");
        lab.git("other", "push -q origin main :feat");
        lab.git("feat", "fetch -q --prune");
        assert_eq!(
            lab.left(&task, &feat),
            own(),
            "only the default branch has it"
        );
        let moved = here(&task, &feat, "merged").unwrap().task;
        assert!(
            moved.baselines[0].begun,
            "that is not an untouched repository"
        );
    }

    #[test]
    fn what_nobody_landed_is_named_whoever_made_it() {
        let lab = Lab::new();
        let task = lab.task(&lab.at.join("main"));
        lab.git("", "clone -q remote.git other");
        lab.commit("other", "theirs");
        lab.git("other", "push -q origin main:wip");
        lab.git("main", "pull -q --ff-only origin wip");
        let feat = lab.worktree("feat", "feat");
        assert_eq!(lab.left(&task, &feat), (lines(&["commit theirs"]), 0));
    }

    #[test]
    fn a_change_that_was_brought_over_is_not_left_behind() {
        let lab = Lab::new();
        let task = lab.task(&lab.at.join("main"));
        let over = lab.commit("main", "over");
        lab.commit("main", "kept");
        let feat = lab.worktree("feat", "feat");
        lab.commit("feat", "first");
        lab.git("feat", &format!("cherry-pick {over}"));
        assert_eq!(lab.left(&task, &feat), (lines(&["commit kept"]), 0));
        // Where the default branch has it already, it does not count.
        lab.git("feat", "push -q origin feat:main");
        let next = lab.worktree("next", "next");
        let named = ["commit kept", "commit over"];
        assert_eq!(lab.left(&task, &next), (lines(&named), 0));
    }

    #[test]
    fn repositories_in_the_root_do_not_go_unsaid() {
        let lab = Lab::new();
        let main = lab.at.join("main");
        fs::create_dir_all(main.join(".git/info")).unwrap();
        fs::write(main.join(".git/info/exclude"), "api\nweb\n").unwrap();
        lab.git("main", "clone -q ../remote.git api");
        let task = lab.task(&main);
        let feat = lab.worktree("feat", "feat");
        let moved = here(&task, &feat, "").unwrap().task;
        assert_eq!(moved.moves[0].absent, ["api"]);
        let said = moved.moves[0].line();
        assert!(said.contains("not checked any more: api"), "{said}");

        // Work in one of them, and one that came later, here and there.
        lab.commit("main/api", "own");
        lab.git("main/api", "push -q");
        lab.git("main", "clone -q ../remote.git web");
        lab.git("feat", "clone -q ../remote.git web");
        let named = [
            "commit own in api",
            "web, a repository that was not there when the task began",
        ];
        assert_eq!(lab.left(&task, &feat), (lines(&named), 0));
    }
}
