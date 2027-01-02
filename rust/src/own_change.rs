//! What a task changed in a repository, told apart from what others merged meanwhile.
//!
//! As long as a branch has commits the default branch does not, the point where the two parted says
//! where its change begins. The merge takes that point away: the default branch now holds the work,
//! nothing lies between them, and all that anybody merged since the task began looks like its own.
//! What still tells the two apart is where the commits came from. Git keeps a log of every commit
//! `HEAD` has stood on in a checkout, and harness a record of those the task ran something on. They are
//! the task's, unless one was only looked at, or was on the default branch by then.
//!
//! Merged, the default branch has them, and for each of them the merge that took it in. A piece of the
//! work is what such a commit has over the default branch as it stood just before that merge, so a task
//! answers for the same files the day after a merge as the day before it, and for those of all its
//! pull requests.
//!
//! Squashed, the default branch has their content in a commit nobody made here. So of the commits it does
//! not have, a file counts that something else on the default branch changed too. What was given up,
//! amended away or never merged has left nothing there.
//!
//! A doubt never favours the task. Where the log does not reach back to its start, where it worked on the
//! default branch itself, or where nothing at all is known of its work, everything since it began counts.
use std::cmp::Ordering;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use serde_json::Value;

use crate::paths::{self, Project};
use crate::tasks::{self, Task};
use crate::{claims, evidence, gitdir, util};

/// One piece of a task's change: what `to` has and `from` has not.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    /// Empty when git cannot say where the change began.
    pub from: String,
    /// The commit it ends at. None for the checkout as it stands, the uncommitted included.
    pub to: Option<String>,
    /// The files that count, where the others between the two do not. Empty when all of them do.
    pub only: Vec<String>,
}

impl Piece {
    fn whole(from: String, to: Option<String>) -> Self {
        let only = Vec::new();
        Self { from, to, only }
    }

    fn files(&self, repo: &Path) -> Option<Vec<String>> {
        let mut files = match &self.to {
            Some(to) => util::git_files_between(repo, &self.from, to),
            None => match crate::task_snapshot::clean_review_head(repo) {
                Some(head) => util::git_files_between(repo, &self.from, &head),
                None => util::git_changed_files(repo, &self.from),
            },
        }?;
        files.retain(|file| self.only.is_empty() || self.only.contains(file));
        Some(files)
    }

    /// What git is given after `--` to show those files. Nothing when all of them count.
    pub fn paths(&self) -> Vec<String> {
        let literal = |file| format!(":(top,literal){file}");
        self.only.iter().map(literal).collect()
    }
}

/// The pieces a task's change in `repo` is made of: the checkout as it stands, or, once the default branch holds
/// that, what was merged, and after it the checkout if anything there is not committed.
#[cfg(test)]
pub(crate) fn pieces(repo: &Path, task: &Task) -> Vec<Piece> {
    let _once = util::Reading::begin();
    pieces_for_scope(
        repo,
        task,
        crate::task_scope::for_review(repo, task).as_ref(),
    )
}

pub(crate) fn pieces_for_scope(
    repo: &Path,
    task: &Task,
    scope: Option<&crate::task_scope::Scope>,
) -> Vec<Piece> {
    if scope.is_some_and(|scope| !scope.moved && !scope.blocked) {
        return Vec::new();
    }
    let mut pieces = raw_pieces(repo, task);
    // A summary and the actual review diff must describe the same paths. An empty
    // pathspec means *all* files in git, so drop an empty piece altogether.
    if let Some(scope) = scope {
        pieces.retain_mut(|piece| {
            if piece.to.is_some() || scope.excluded.is_empty() {
                return true;
            }
            let Some(mut paths) = piece.files(repo) else {
                return true;
            };
            paths.retain(|path| !scope.excluded.contains(path));
            piece.only = paths;
            !piece.only.is_empty()
        });
    }
    pieces
}

/// The branch range, including work that predates this task. The report uses
/// its commit-to-commit stats even when there is nothing new to review.
pub(crate) fn raw_pieces(repo: &Path, task: &Task) -> Vec<Piece> {
    merged(repo, task).unwrap_or_else(|| vec![Piece::whole(tasks::change_base(repo, task), None)])
}

/// The conservative range, before filtering unchanged inherited paths.
pub(crate) fn raw_files(repo: &Path, task: &Task) -> Option<Vec<String>> {
    let mut found = BTreeSet::new();
    for piece in raw_pieces(repo, task) {
        found.extend(piece.files(repo)?);
    }
    Some(found.into_iter().collect())
}

/// Every path the task changed, including new and uncommitted files.
pub fn files(repo: &Path, task: &Task) -> Option<Vec<String>> {
    let _once = util::Reading::begin();
    match crate::task_scope::for_review(repo, task) {
        Some(scope) => scope.files(repo, task),
        None => raw_files(repo, task),
    }
}

/// [`pieces`], once the default branch holds `HEAD` and has gained something since the task began.
fn merged(repo: &Path, task: &Task) -> Option<Vec<Piece>> {
    let configured = Project::new(repo)
        .config()
        .map(|config| config.project.base.clone())
        .unwrap_or_default();
    let (main, parted) = util::git_default_branch(repo, &configured)?;
    let (start, head) = (tasks::began_at(repo, task), util::git_head(repo));
    if start.is_empty() || parted != head {
        return None;
    }
    let since = format!("^{start}");
    let listed = ask(repo, &["rev-list", "--parents", &main, &since, "--"])?;
    let gained = Gained::read(&listed);
    if gained.line.is_empty() {
        return None;
    }
    let own = own(repo, task, [&main, &start, &head], &gained);
    let mut out = own.unwrap_or_default();
    // Nothing is known of the task's work: it may have been done where nobody kept a record.
    if out.is_empty() {
        let began = ask(repo, &["merge-base", &start, &head])?;
        out.push(Piece::whole(began, None));
    }
    let checkout = out.iter().any(|piece| piece.to.is_none());
    // A merged change may still have local edits. A clean observation of
    // exactly this commit answers that question for this page alone.
    if !checkout
        && crate::task_snapshot::clean_review_head(repo).as_deref() != Some(head.as_str())
        && !util::git_changed_files(repo, &head)?.is_empty()
    {
        out.push(Piece::whole(head, None));
    }
    Some(out)
}

/// The commits of a task that began at `start`: those the default branch, `main`, has by now, and those it
/// has not. None when that cannot be told.
fn commits<'a>(
    repo: &Path,
    task: &Task,
    [main, start]: [&str; 2],
    gained: &Gained<'a>,
) -> Option<(BTreeSet<&'a str>, BTreeSet<String>)> {
    let logs = gitdir::of(repo).ok()??;
    let moves = since_it_began(&logs.own.join("logs/HEAD"), task, start)?;

    // Which commit of its line the default branch was on, and when, by git's log of it here. Where it moved
    // in one step with this checkout, the work came from here.
    let name = ask(repo, &["rev-parse", "--symbolic-full-name", main])?;
    let on_line = |commit: &str| gained.line.iter().position(|one| *one == commit);
    let stood: Vec<(i64, usize)> = log(&logs.common.join("logs").join(name))
        .unwrap_or_default()
        .iter()
        .filter(|one| !moves.contains(one))
        .filter_map(|one| Some((one.at, on_line(&one.to)?)))
        .collect();
    let had = |commit: &str, at: i64| {
        let by = gained.by[commit];
        let there = on_line(by);
        stood.iter().any(|(when, tip)| match at.cmp(when) {
            Ordering::Less => false,
            // Git has whole seconds. A pull moves the default branch and the checkout to one commit within one.
            Ordering::Equal => commit == by && Some(*tip) == there,
            Ordering::Greater => Some(*tip) >= there,
        })
    };

    let (mut has, mut has_not) = (BTreeSet::new(), BTreeSet::new());
    let mut here = BTreeSet::new();
    for one in &moves {
        let Some(made) = one.brought() else { continue };
        match gained.by.get_key_value(one.to.as_str()) {
            Some(_) if !made && had(&one.to, one.at) => continue,
            Some((commit, _)) => has.insert(*commit),
            None => has_not.insert(one.to.clone()),
        };
        here.insert(one.to.as_str());
    }
    // Work done beside this checkout is not in its log, but what harness ran on it is on the task's record.
    let place = paths::place(repo);
    let mut ran: BTreeMap<String, i64> = BTreeMap::new();
    for project in claims::projects(task) {
        if paths::place(&project.root) != place {
            continue;
        }
        for row in evidence::entries(&project, 0, &task.id) {
            let said = |key: &str| row.get(key).and_then(Value::as_str).unwrap_or_default();
            let at = util::parse_iso(said("at")).map_or(i64::MIN, |at| at.timestamp());
            let first = ran.entry(said("head").to_string()).or_insert(at);
            *first = at.min(*first);
        }
    }
    for (commit, at) in ran {
        if commit.len() < 7 || here.iter().any(|known| known.starts_with(&commit)) {
            continue;
        }
        let mut known = gained.by.iter();
        match known.find(|(known, _)| known.starts_with(&commit)) {
            None => drop(has_not.insert(commit)),
            Some((known, _)) if had(known, at) => {}
            Some((known, by)) if known == by => drop(has.insert(*known)),
            Some((_, by)) => {
                // Nobody wrote down where that work ended, so all that was merged with it counts.
                let with = gained.parents[by][1..].iter().copied();
                has.extend(with.filter(|tip| gained.by.get(tip) == Some(by)));
            }
        }
    }
    Some((has, has_not))
}

/// The review page and the attestation must agree on why there is nothing to sign.
pub(crate) fn empty_review(task: &Task) -> Option<String> {
    let main = only_pulled(task)?;
    Some(format!(
        "{} has no commits authored by this task and no uncommitted changes: only a fast-forward from {main}",
        task.id
    ))
}

/// #407: only a clean fast-forward from the remote default branch can excuse review.
/// Keep every other gate conservative. Local merges, resets, another checkout's work,
/// incomplete logs and multiple repositories all retain the usual verdict.
pub(crate) fn only_pulled(task: &Task) -> Option<String> {
    let repo = Path::new(&task.root);
    if task.baselines.len() != 1 || !task.baselines[0].path.is_empty() || !task.moves.is_empty() {
        return None;
    }
    let start = &task.baselines[0].head;
    let head = util::git_head(repo);
    if head.is_empty() || head == *start || start.is_empty() {
        return None;
    }
    let logs = gitdir::of(repo).ok()??;
    let moves = since_it_began(&logs.own.join("logs/HEAD"), task, start)?;
    let mut steps = moves
        .iter()
        .filter(|one| one.from != one.to && !one.from.bytes().all(|b| b == b'0'));
    let first = steps.next()?;
    if first.from != *start || moves.last()?.to != head {
        return None;
    }
    if !std::iter::once(first).chain(steps).all(|one| {
        (one.why.starts_with("merge ") || one.why.starts_with("pull"))
            && one.why.ends_with(": Fast-forward")
    }) {
        return None;
    }
    let configured = Project::new(repo).config().ok()?.project.base.clone();
    let (main, parted) = util::git_default_branch(repo, &configured)?;
    let reference = ask(repo, &["rev-parse", "--symbolic-full-name", &main])?;
    if parted != head
        || !reference.starts_with("refs/remotes/")
        || !crate::task_snapshot::current_status(repo)?.is_empty()
    {
        return None;
    }
    let listed = ask(
        repo,
        &["rev-list", "--parents", &main, &format!("^{start}"), "--"],
    )?;
    let gained = Gained::read(&listed);
    let (merged, pending) = commits(repo, task, [&main, start], &gained)?;
    (merged.is_empty() && pending.is_empty() && tasks::repo_paths(repo) == [""]).then_some(main)
}

/// The pieces of what the task did, as far as the default branch has it. None when that cannot be told.
fn own(
    repo: &Path,
    task: &Task,
    [main, start, head]: [&str; 3],
    gained: &Gained,
) -> Option<Vec<Piece>> {
    let (has, has_not) = commits(repo, task, [main, start], gained)?;
    // From where a tip left the default branch, or from where the task began if that is later. Where
    // neither came after the other, from where it left, as before the merge.
    let piece = |tip: &str, main: &str| {
        let bases = ask(repo, &["merge-base", "--all", tip, main, start])?;
        let left = bases.lines().find(|base| *base != start);
        let from = left.or(bases.lines().next())?.to_string();
        Some(Piece::whole(from, Some(tip.to_string())))
    };
    let mut out = Vec::new();
    // The commits of those pieces, each with the side of the default branch that it is held against.
    let mut own = Vec::new();
    let mut until = start.to_string();
    if has.iter().any(|commit| gained.by[commit] == *commit) {
        // Nothing marks off work on the default branch itself from what others did there, so everything since
        // the start counts, up to where the checkout stands, or to the end of the default branch if some of
        // that work is not in the checkout.
        let held = gained.before([head], |_| true);
        let whole = has.iter().all(|one| *one == head || held.contains(one));
        let to = (!whole).then(|| gained.line[gained.line.len() - 1].to_string());
        until = to.as_deref().unwrap_or(head).to_string();
        out.push(Piece::whole(ask(repo, &["merge-base", start, &until])?, to));
    } else {
        for by in &gained.line {
            let with = |commit: &str| gained.by.get(commit) == Some(by);
            let brought: Vec<&str> = has.iter().copied().filter(|one| with(one)).collect();
            let older = gained.before(brought.iter().copied(), with);
            for tip in brought.iter().filter(|commit| !older.contains(*commit)) {
                let main = gained.parents[by][0];
                out.push(piece(tip, main)?);
                let its = touched(repo, &[*tip], &[main, start])?;
                own.extend(its.into_iter().map(|commit| (commit, main)));
            }
        }
    }

    // A squash puts the work on the default branch in a commit that is nobody's here, and so does a rebase
    // there. What tells of it are the files. Each is looked for at the newest commit that touched it, since the
    // older ones are mostly the same work before it was amended or rebased. A piece can lack such a file too:
    // if it was squashed, and the branch went on and was merged, the default branch had the file by then.
    let ours: HashSet<String> = own.iter().map(|(commit, _)| commit.id.clone()).collect();
    if !has_not.is_empty() {
        let tips: Vec<&str> = has_not.iter().map(String::as_str).collect();
        let loose = touched(repo, &tips, &[main, start])?;
        own.splice(0..0, loose.into_iter().map(|commit| (commit, main)));
    }
    let mut known = HashSet::new();
    for piece in &out {
        known.extend(piece.files(repo)?);
    }
    let mut files = own.iter().flat_map(|(commit, _)| &commit.files);
    if files.all(|file| known.contains(file)) {
        return Some(out);
    }
    let others = touched(repo, &[main], &[start, &until])?;
    let others = others.iter().filter(|commit| !ours.contains(&commit.id));
    let landed: HashSet<&String> = others.flat_map(|commit| &commit.files).collect();
    for (commit, main) in own {
        let missing = |file: &String| landed.contains(file) && !known.contains(file);
        if !commit.files.iter().any(missing) {
            continue;
        }
        let mut piece = piece(&commit.id, main)?;
        let all = piece.files(repo)?;
        if !all.iter().any(missing) {
            continue;
        }
        let some = all.iter().filter(|file| landed.contains(file)).cloned();
        let some: Vec<String> = some.collect();
        known.extend(some.iter().cloned());
        if some.len() < all.len() {
            piece.only = some;
        }
        out.push(piece);
    }
    Some(out)
}

fn ask(repo: &Path, args: &[&str]) -> Option<String> {
    let (code, said, _) = util::git_ask(repo, args);
    (code == 0).then_some(said)
}

/// A commit, and the files that it changed itself: of a merge, those that are like neither side.
struct Touched {
    id: String,
    files: Vec<String>,
}

/// The commits that `tips` have and `not` have not, the newest first. None when git does not know one of them.
fn touched(repo: &Path, tips: &[&str], not: &[&str]) -> Option<Vec<Touched>> {
    let mut args = vec![
        "log",
        "--no-show-signature",
        "--format=%x01%H",
        "--date-order",
    ];
    args.extend(["-z", "-c", "--no-renames", "--name-only"]);
    args.extend(tips);
    args.push("--not");
    args.extend(not);
    args.push("--");
    let mut found: Vec<Touched> = Vec::new();
    for word in ask(repo, &args)?
        .split('\0')
        .map(|word| word.trim_start_matches('\n'))
    {
        if let Some(id) = word.strip_prefix('\u{1}') {
            let (id, files) = (id.to_string(), Vec::new());
            found.push(Touched { id, files });
        } else if let (Some(one), false) = (found.last_mut(), word.is_empty()) {
            one.files.push(word.to_string());
        }
    }
    Some(found)
}

/// What the default branch gained since a commit.
struct Gained<'a> {
    parents: HashMap<&'a str, Vec<&'a str>>,
    /// Its own line, the oldest first: the merges into it, and what was committed on it.
    line: Vec<&'a str>,
    /// For each commit, the one of that line that brought it in. One of the line brought in itself.
    by: HashMap<&'a str, &'a str>,
}

impl<'a> Gained<'a> {
    /// From what `git rev-list --parents` lists: a commit and its parents a line, the newest first.
    fn read(listed: &'a str) -> Self {
        let mut parents = HashMap::new();
        for ids in listed.lines() {
            let mut ids = ids.split(' ');
            parents.insert(ids.next().unwrap_or_default(), ids.collect::<Vec<_>>());
        }
        let mut line = Vec::new();
        let mut at = listed.split([' ', '\n']).next();
        while let Some((commit, above)) = at.and_then(|commit| parents.get_key_value(commit)) {
            line.push(*commit);
            at = above.first().copied();
        }
        line.reverse();
        let mut by = HashMap::new();
        for one in &line {
            let mut waiting = vec![*one];
            while let Some(commit) = waiting.pop() {
                if let (Some(above), Entry::Vacant(free)) = (parents.get(commit), by.entry(commit))
                {
                    free.insert(*one);
                    waiting.extend(above);
                }
            }
        }
        Self { parents, line, by }
    }

    /// All that came before any of `commits`, as far back as `along` goes.
    fn before<'b>(
        &self,
        commits: impl IntoIterator<Item = &'b str>,
        along: impl Fn(&str) -> bool,
    ) -> HashSet<&'a str> {
        let above = |commit: &str| self.parents.get(commit).into_iter().flatten().copied();
        let mut found = HashSet::new();
        let mut waiting: Vec<&str> = commits.into_iter().flat_map(above).collect();
        while let Some(commit) = waiting.pop() {
            if self.by.contains_key(commit) && along(commit) && found.insert(commit) {
                waiting.extend(above(commit));
            }
        }
        found
    }
}

/// One line of a log that git keeps of a branch, or of `HEAD` in a checkout:
/// `<from> <to> <name> <<email>> <seconds> <zone>`, a tab, and why.
#[derive(PartialEq)]
struct Move {
    from: String,
    to: String,
    at: i64,
    why: String,
}

impl Move {
    fn read(line: &str) -> Option<Self> {
        let (who, why) = line.split_once('\t').unwrap_or((line, ""));
        let mut ids = who.split(' ').map(String::from);
        let (from, to) = (ids.next()?, ids.next()?);
        let at = who.rsplit(' ').nth(1)?.parse().ok()?;
        let why = why.to_string();
        Some(Self { from, to, at, why })
    }

    /// Whether the commit that `HEAD` came to was made here, or else taken over from another branch. None when it
    /// is neither: another branch was checked out, a branch was renamed, a rebase went to where it starts.
    fn brought(&self) -> Option<bool> {
        let (action, detail) = self.why.split_once(": ").unwrap_or((&self.why, ""));
        let none = |commit: &str| commit.bytes().all(|digit| digit == b'0');
        let names = detail
            .strip_prefix("moving from ")
            .and_then(|names| names.split_once(" to "));
        let visited = action == "checkout" && names.is_some_and(|(old, new)| old != new);
        let steps = ["(start)", "(reset)", "(abort)", "(finish)"];
        let went = steps.iter().any(|step| action.ends_with(step));
        let renamed = none(&self.from) || none(&self.to);
        if self.from == self.to || visited || renamed || went {
            return None;
        }
        let pulled = action.starts_with("merge ") || action.starts_with("pull");
        let moved = matches!(action, "reset" | "checkout" | "branch");
        Some(!(moved || pulled && detail == "Fast-forward"))
    }
}

/// All lines of such a log, the oldest first. None when it is not there, or one of them is something else.
fn log(file: &Path) -> Option<Vec<Move>> {
    let text = std::fs::read(file).ok()?;
    String::from_utf8_lossy(&text)
        .lines()
        .map(Move::read)
        .collect()
}

/// Git drops a line of a log after so many days when no branch holds its commit any more, and leaves no gap.
const KEPT_DAYS: i64 = 30;

/// Where `HEAD` went in this checkout since the task began. None when its log does not tell all of that:
/// when it began later than the task, has a gap, or may have lost lines to its age. None as well when its
/// times go back, since they say where in it the task began and a commit can be given any date.
fn since_it_began(file: &Path, task: &Task, start: &str) -> Option<Vec<Move>> {
    let began = util::parse_iso(&task.created).ok()?.timestamp();
    let mut moves = log(file)?;
    // So many lines are from before the task. Where there are none, the checkout was made after it, or had
    // not moved until then.
    let earlier = moves.partition_point(|one| one.at < began);
    let first = &moves.first()?.from;
    let reaches = earlier > 0 || first == start || first.bytes().all(|digit| digit == b'0');
    let mut two = moves[earlier.saturating_sub(1)..].windows(2);
    let whole = two.all(|two| two[0].to == two[1].from);
    let fresh = util::now().timestamp() - began <= KEPT_DAYS * 86_400;
    let told = reaches && whole && fresh && moves.is_sorted_by_key(|one| one.at);
    told.then(|| moves.split_off(earlier))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::evidence::CommandSpec;
    use crate::testutil::{self, Home};

    /// The checkout of a task, and beside it the one where the default branch moves: what others commit
    /// there, and what they merge. It has to be another one, since what is committed in a checkout is
    /// what tells whose it is.
    struct World {
        home: Home,
        here: PathBuf,
        main: PathBuf,
        task: Task,
    }

    fn git(at: &Path, words: &str) {
        let who = ["user.name=t", "user.email=t@example.invalid"];
        let mut all = vec!["git", "-c", who[0], "-c", who[1]];
        all.extend(words.split(' '));
        let (code, _, err) = util::capture(&util::strings(&all), at, util::GIT_TIMEOUT, &[]);
        assert_eq!(code, 0, "git {words}: {err}");
    }

    /// One new file, committed where `at` stands. Its name says whose it is.
    fn commit(at: &Path, file: &str) {
        std::fs::write(at.join(file), format!("{file}\n")).unwrap();
        git(at, "add -A");
        git(at, &format!("commit -q -m {file}"));
    }

    /// Git has whole seconds, in its log and in a commit: what comes now is later than what came before.
    fn next_second() {
        std::thread::sleep(std::time::Duration::from_millis(1100));
    }

    fn days_ago(days: i64) -> String {
        util::iso(util::now() - chrono::Duration::days(days))
    }

    fn begin(at: &Path) -> Task {
        tasks::create(at, None, "Ship it", "", "", None, true, &[], &[], &[], None).unwrap()
    }

    const CONTRACT: &str = r#"[project]
id = "demo"

[gates]
verify = "true"

[[dod.item]]
id = "theirs"
text = "What others did is announced"
run = "false"
when = ["theirs*"]

[[dod.item]]
id = "mine"
text = "What the task did is announced"
run = "false"
when = ["mine*"]
"#;

    impl World {
        fn new(prefix: &str) -> Self {
            let mut home = Home::new(prefix);
            home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
            home.set_more("GIT_CONFIG_NOSYSTEM", "1");
            let (here, main) = (home.dir.path().join("here"), home.dir.path().join("main"));
            testutil::repository(&here);
            std::fs::create_dir_all(here.join(".harness")).unwrap();
            std::fs::write(here.join(".harness/project.toml"), CONTRACT).unwrap();
            git(&here, "add -A");
            git(&here, "commit -q -m contract");
            git(&here, "switch -q -c feat");
            git(&here, &format!("worktree add -q {} main", main.display()));
            let task = begin(&here);
            Self {
                home,
                here,
                main,
                task,
            }
        }

        /// One more checkout, on a branch of its own.
        fn lane(&self, branch: &str) -> PathBuf {
            let at = self.home.dir.path().join(branch);
            git(
                &self.here,
                &format!("worktree add -q -b {branch} {} main", at.display()),
            );
            at
        }

        /// The default branch takes `branch` in, the way a pull request is merged.
        fn merge(&self, branch: &str) {
            git(&self.main, &format!("merge -q --no-ff --no-edit {branch}"));
        }

        /// The other way: one commit with all that `branch` has.
        fn squash(&self, branch: &str) {
            git(&self.main, &format!("merge -q --squash {branch}"));
            git(&self.main, "commit -q -m squashed");
        }

        /// Another task begins in this checkout.
        fn next_task(&mut self) {
            next_second();
            self.task = begin(&self.here);
        }

        /// A check of the task that ran in the checkout at `at`.
        fn run(&self, at: &Path) {
            let (project, run) = (Project::new(at), CommandSpec::Args(vec!["true".into()]));
            let id = &self.task.id;
            evidence::run_recorded(&project, &run, "", id, None, &[], false, None).unwrap();
        }

        fn files(&self) -> Vec<String> {
            files(&self.here, &self.task).unwrap()
        }

        fn counts_from_the_start(&self) -> bool {
            let from = self.task.base.clone();
            pieces(&self.here, &self.task) == [Piece::whole(from, None)]
        }
    }

    #[test]
    fn merged_review_reads_status_once_and_still_finds_later_edits() {
        let world = World::new("review-merged-status-");
        commit(&world.here, "mine");
        world.merge("feat");
        commit(&world.main, "theirs");
        let asked = testutil::asked_of_git(world.home.env(), &world.here, || {
            let page = crate::review::of_task(&world.task).unwrap();
            assert!(page.contains("What changed: 1 file"), "{page}");
        });
        let checks: Vec<_> = asked.iter().filter(|s| s.starts_with("status ")).collect();
        assert_eq!(checks.len(), 1, "{asked:?}");
        assert!(checks[0].contains("--ignore-submodules=none"));
        std::fs::write(world.here.join("test_after_merge.py"), "x = 1\n").unwrap();
        let page = crate::review::of_task(&world.task).unwrap();
        assert!(page.contains("test_after_merge.py"), "{page}");
    }

    /// Pull request 643 was merged two minutes after it was opened. From then on its task answered for 291
    /// files instead of 5, and for the reviews and rehearsals that those of the others called for.
    #[test]
    fn a_merge_does_not_change_what_a_task_answers_for() {
        let world = World::new("own-merge-");
        commit(&world.here, "mine-1");
        commit(&world.main, "theirs-1");
        git(&world.here, "merge -q --no-edit main");
        commit(&world.here, "mine-2");
        commit(&world.main, "theirs-2");
        assert_eq!(world.files(), ["mine-1", "mine-2"], "before the merge");

        world.merge("feat");
        commit(&world.main, "theirs-3");
        assert_eq!(world.files(), ["mine-1", "mine-2"], "after it");
        let page = crate::review::of_task(&world.task).unwrap();
        assert!(page.contains("What changed: 2 files, +2 -0"), "{page}");
        let results = tasks::evaluate(&world.here, &world.task, true).unwrap();
        let status = |id: &str| {
            results
                .iter()
                .find(|one| one.id == id)
                .unwrap()
                .status
                .clone()
        };
        assert_eq!([status("theirs"), status("mine")], ["skip", "fail"]);

        // The checkout goes on to what the default branch holds now, and to work that is not committed.
        git(&world.here, "merge -q --ff-only main");
        assert_eq!(world.files(), ["mine-1", "mine-2"], "further on");
        assert_eq!(pieces(&world.here, &world.task).len(), 1);
        std::fs::write(world.here.join("mine-3"), "x\n").unwrap();
        assert_eq!(world.files(), ["mine-1", "mine-2", "mine-3"]);
        let page = crate::review::of_task(&world.task).unwrap();
        assert!(page.contains("What changed: 3 files, +2 -0"), "{page}");
    }

    #[test]
    fn every_pull_request_of_a_task_counts() {
        let world = World::new("own-several-");
        commit(&world.here, "mine-1");
        world.merge("feat");
        commit(&world.main, "theirs-1");
        // One more on the same branch, and one on a branch cut from what the default branch holds by now.
        commit(&world.here, "mine-2");
        world.merge("feat");
        commit(&world.main, "theirs-2");
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
        git(&world.here, "switch -q -c next main");
        commit(&world.here, "mine-3");
        world.merge("next");
        commit(&world.main, "theirs-3");
        assert_eq!(world.files(), ["mine-1", "mine-2", "mine-3"]);
    }

    /// Squashed, the work is on the default branch as a commit nobody made here.
    #[test]
    fn a_squashed_pull_request_counts_by_the_branch_it_came_from() {
        let mut world = World::new("own-squash-");
        commit(&world.here, "mine-1");
        world.squash("feat");
        commit(&world.main, "theirs-1");
        assert_eq!(world.files(), ["mine-1"]);
        git(&world.here, "switch -q -c next main");
        commit(&world.here, "mine-2");
        world.squash("next");
        commit(&world.main, "theirs-2");
        // The branch is not left this time: it starts afresh from what the default branch holds by now.
        git(&world.here, "checkout -q -B next main");
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
        commit(&world.here, "mine-3");
        world.squash("next");
        // And here it is deleted, and another one gets its name.
        git(&world.here, "switch -q --detach main");
        git(&world.here, "branch -q -D next");
        git(&world.here, "switch -q -c next main");
        commit(&world.here, "mine-4");
        world.merge("next");
        assert_eq!(world.files(), ["mine-1", "mine-2", "mine-3", "mine-4"]);

        // The next task in this checkout answers for none of that, and not for what lands of it later.
        git(&world.here, "switch -q -c late");
        commit(&world.here, "mine-5");
        git(&world.here, "switch -q next");
        world.next_task();
        commit(&world.here, "other-1");
        world.squash("late");
        world.merge("next");
        assert_eq!(world.files(), ["other-1"]);
    }

    /// Commits that were made again, or given up, are not one more piece of the work.
    #[test]
    fn work_that_was_put_into_other_commits_counts_once() {
        let mut world = World::new("own-again-");
        world.next_task();
        commit(&world.here, "given-up-1");
        git(&world.here, "reset -q --hard HEAD~1");
        commit(&world.here, "mine-1");
        commit(&world.here, "given-up-2");
        git(&world.here, "reset -q --hard HEAD~1");
        commit(&world.main, "theirs-1");
        git(&world.here, "rebase -q main");
        commit(&world.here, "mine-2");
        git(&world.here, "commit -q --amend -m again");
        commit(&world.here, "given-up-3");
        git(&world.here, "rm -q given-up-3");
        git(&world.here, "commit -q -m gone");
        world.merge("feat");
        commit(&world.main, "theirs-2");
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
        git(&world.here, "switch -q -c next main");
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
        assert_eq!(pieces(&world.here, &world.task).len(), 1);
    }

    /// Squashed, the work is known only by the commits it was made in, and those are where the branch left them.
    #[test]
    fn a_squashed_branch_that_takes_the_default_branch_in_still_counts() {
        let world = World::new("own-squash-on-");
        commit(&world.here, "mine-1");
        world.squash("feat");
        commit(&world.main, "theirs-1");
        git(&world.here, "merge -q --no-edit main");
        git(&world.here, "switch -q --detach main");
        assert_eq!(world.files(), ["mine-1"]);
    }

    /// Then nothing lies between the two for the first pull request, although the second one has its commits too.
    #[test]
    fn a_branch_that_was_squashed_and_later_merged_counts_for_both() {
        let world = World::new("own-squash-merge-");
        commit(&world.here, "mine-1");
        world.squash("feat");
        commit(&world.main, "theirs-1");
        git(&world.here, "merge -q --no-edit main");
        commit(&world.here, "mine-2");
        world.merge("feat");
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
        // The checkout goes back to where the task began.
        let start = &world.task.base;
        git(&world.here, &format!("switch -q --detach {start}"));
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
    }

    /// The branch is put on the default branch: once after its squash, when the checkout has pulled that before,
    /// and once before it.
    #[test]
    fn a_squashed_branch_that_starts_afresh_still_counts() {
        let world = World::new("own-squash-reset-");
        commit(&world.here, "mine-1");
        git(&world.here, "commit -q --amend -m again");
        world.squash("feat");
        commit(&world.main, "theirs-1");
        let start = &world.task.base;
        git(&world.here, &format!("switch -q -c pulled {start}"));
        git(&world.here, "merge -q --ff-only main");
        git(&world.here, "switch -q feat");
        git(&world.here, "reset -q --hard main");
        commit(&world.here, "mine-2");
        git(&world.here, "branch kept");
        commit(&world.main, "theirs-2");
        git(&world.here, "reset -q --hard main");
        world.squash("kept");
        git(&world.here, "merge -q --ff-only main");
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
        assert_eq!(pieces(&world.here, &world.task).len(), 2);
    }

    /// It is in neither side of that merge, and so in none of the other commits.
    #[test]
    fn a_squash_counts_what_was_added_while_merging() {
        let world = World::new("own-squash-with-");
        commit(&world.here, "mine-1");
        commit(&world.main, "theirs-1");
        git(&world.here, "merge -q --no-commit main");
        commit(&world.here, "mine-2");
        world.squash("feat");
        git(&world.here, "switch -q --detach main");
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
    }

    /// The default branch never got it, so it is no part of what the task changed there.
    #[test]
    fn work_that_was_amended_away_does_not_come_back() {
        let world = World::new("own-stray-");
        // A file that should not have been there leaves the commit after a rebase.
        std::fs::write(world.here.join("stray-1"), "x\n").unwrap();
        commit(&world.here, "mine-1");
        commit(&world.main, "theirs-1");
        git(&world.here, "rebase -q main");
        git(&world.here, "rm -q -f stray-1");
        git(&world.here, "commit -q --amend --no-edit");
        // And another one when the commit is taken back and made again.
        std::fs::write(world.here.join("stray-2"), "x\n").unwrap();
        commit(&world.here, "mine-2");
        git(&world.here, "reset -q --soft HEAD~1");
        git(&world.here, "rm -q -f stray-2");
        git(&world.here, "commit -q -m again");
        world.merge("feat");
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
        let page = crate::review::of_task(&world.task).unwrap();
        assert!(page.contains("What changed: 2 files, +2 -0"), "{page}");
    }

    /// Two branches that somebody else works on: one is looked at and lands, one is brought up to date here
    /// and does not.
    #[test]
    fn work_that_was_only_looked_at_does_not_count() {
        let world = World::new("own-looked-");
        let [lands, waits] = ["lands", "waits"].map(|name| world.lane(name));
        git(&world.here, "branch -q looked waits");
        commit(&lands, "theirs-1");
        commit(&waits, "theirs-2");
        git(&world.here, "switch -q --detach lands");
        git(&world.here, "switch -q looked");
        git(&world.here, "merge -q --ff-only waits");
        git(&world.here, "switch -q feat");
        commit(&world.here, "mine-1");
        world.merge("lands");
        world.merge("feat");
        assert_eq!(world.files(), ["mine-1"]);
    }

    /// The commits of a branch by another name are the same commits, and nobody made them again.
    #[test]
    fn a_branch_that_was_renamed_is_still_told_from_the_rest() {
        let world = World::new("own-renamed-");
        commit(&world.main, "theirs-1");
        git(&world.here, "merge -q --ff-only main");
        git(&world.here, "branch -m feat renamed");
        commit(&world.here, "mine-1");
        world.merge("renamed");
        assert_eq!(world.files(), ["mine-1"]);
    }

    #[test]
    fn only_a_clean_remote_fast_forward_skips_review() {
        let world = World::new("own-ff-only-");
        let copy = world.home.dir.path().join("copy");
        git(&world.main, &format!("clone -q . {}", copy.display()));
        let mut task = begin(&copy);
        commit(&world.main, "auth.rs");
        git(&copy, "fetch -q origin");
        git(&copy, "merge -q --ff-only origin/main");
        let verdict = |task: &Task| {
            tasks::evaluate(&copy, task, false)
                .unwrap()
                .into_iter()
                .find(|item| item.id == "reviewed")
                .expect("review verdict")
        };
        assert_eq!(verdict(&task).status, "skip");
        let project = Project::new(&copy);
        let err = crate::fundamentals::review(&mut task, &project, "read", "", true).unwrap_err();
        assert!(
            err.message.contains("no commits authored by this task"),
            "{err:?}"
        );
        std::fs::write(copy.join("auth.rs"), "local edit").unwrap();
        assert_eq!(verdict(&task).status, "fail");
        git(&copy, "commit -q -a -m mine");
        git(&world.main, "switch -q --detach");
        git(&copy, "push -q origin main");
        assert_eq!(verdict(&task).status, "fail");
    }

    /// The way it goes with a server: the default branch is what was fetched from there, and a pull brings
    /// `HEAD` to it within the same second.
    #[test]
    fn a_pull_brings_nothing_of_the_tasks_own() {
        let mut world = World::new("own-pull-");
        let copy = world.home.dir.path().join("copy");
        git(&world.main, &format!("clone -q . {}", copy.display()));
        git(&copy, "switch -q -c feat");
        world.task = begin(&copy);
        world.here = copy;
        commit(&world.here, "mine-1");
        git(&world.here, "push -q origin feat:pushed");
        world.merge("pushed");
        commit(&world.main, "theirs-1");
        git(&world.here, "switch -q main");
        git(&world.here, "pull -q --ff-only");
        next_second();
        world.run(&world.here);
        assert_eq!(world.files(), ["mine-1"]);
        git(&world.here, "switch -q -c next");
        commit(&world.here, "mine-2");
        git(&world.here, "push -q origin next:pushed-2");
        world.squash("pushed-2");
        commit(&world.main, "theirs-2");
        git(&world.here, "switch -q main");
        git(&world.here, "pull -q --ff-only");
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
    }

    #[test]
    fn a_task_that_began_on_a_branch_answers_for_what_it_added() {
        let mut world = World::new("own-later-");
        commit(&world.here, "before");
        world.task = begin(&world.here);
        commit(&world.main, "theirs-1");
        world.merge("feat");
        assert_eq!(
            world.files(),
            Vec::<String>::new(),
            "it has done nothing yet"
        );
        commit(&world.here, "mine-1");
        world.merge("feat");
        assert_eq!(world.files(), ["mine-1"]);

        // Once that branch takes the default branch in, only where it left says what is its own. That was so
        // before the merge, and it is after it. Of the two places git names the later one first, here the start.
        commit(&world.main, "theirs-2");
        next_second();
        commit(&world.here, "before-2");
        world.task = begin(&world.here);
        commit(&world.here, "mine-2");
        git(&world.here, "merge -q --no-edit main");
        assert_eq!(world.files(), ["before-2", "mine-2"]);
        world.merge("feat");
        assert_eq!(world.files(), ["before-2", "mine-2"]);
    }

    /// Work done beside the task's checkout leaves nothing in its log. The runs recorded for the task know of
    /// it, though not of what came after the last of them.
    #[test]
    fn work_done_in_another_checkout_counts() {
        let mut world = World::new("own-lane-");
        let [first, second, third] = ["first", "second", "third"].map(|name| world.lane(name));
        // The task has one more repository. A run there is on a commit that this one does not have.
        let tools = world.here.join("tools");
        testutil::repository(&tools);
        std::fs::create_dir_all(world.here.join(".git/info")).unwrap();
        std::fs::write(world.here.join(".git/info/exclude"), "tools\n").unwrap();
        world.task = begin(&world.here);
        world.run(&tools);
        commit(&first, "mine-1");
        world.run(&first);
        commit(&first, "mine-2");
        world.merge("first");
        // This one is taken over: the branch of the task goes on from it. What somebody else puts on top of
        // that later is merged with it, and is not the task's.
        commit(&second, "mine-3");
        git(&world.here, "merge -q --ff-only second");
        world.run(&world.here);
        commit(&second, "theirs-0");
        world.merge("second");
        // And of this one the default branch gets the content only.
        commit(&third, "mine-4");
        world.run(&third);
        world.squash("third");
        commit(&world.main, "theirs-1");
        git(&world.here, "switch -q -c next main");
        assert_eq!(world.files(), ["mine-1", "mine-2", "mine-3", "mine-4"]);
    }

    /// `harness task move --here` takes the start from the history: the checkout need never have stood on it.
    #[test]
    fn a_task_that_moved_answers_for_its_work_where_it_is() {
        let mut world = World::new("own-moved-");
        let lane = world.lane("lane");
        commit(&lane, "mine-1");
        commit(&world.main, "theirs-1");
        git(&lane, "merge -q --no-edit main");
        commit(&lane, "mine-2");
        world.task = crate::moves::here(&world.task, &lane, "").unwrap().task;
        assert_ne!(
            world.task.base,
            util::git_head(&world.here),
            "another start"
        );
        world.here = lane;
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
        world.merge("lane");
        commit(&world.main, "theirs-2");
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
    }

    /// On the default branch itself nothing marks the work off from what others did there.
    #[test]
    fn work_that_was_forwarded_counts_from_the_start() {
        let world = World::new("own-forward-");
        commit(&world.here, "mine-1");
        git(&world.main, "merge -q --ff-only feat");
        commit(&world.main, "theirs-1");
        assert!(world.counts_from_the_start());
        git(&world.here, "switch -q -c next main");
        commit(&world.here, "mine-2");
        world.merge("next");
        assert!(world.counts_from_the_start());
        assert_eq!(world.files(), ["mine-1", "mine-2", "theirs-1"]);
    }

    /// The run on record tells of it. The checkout of the task need not have that work.
    #[test]
    fn work_that_was_forwarded_from_another_checkout_counts_from_the_start() {
        let world = World::new("own-forward-lane-");
        let lane = world.lane("lane");
        commit(&lane, "mine-1");
        world.run(&lane);
        next_second();
        git(&world.main, "merge -q --ff-only lane");
        commit(&world.main, "theirs-1");
        assert_eq!(world.files(), ["mine-1", "theirs-1"]);
        git(&world.here, "merge -q --ff-only main");
        assert!(world.counts_from_the_start());
    }

    /// The default branch moves in one step with the checkout then, and did not have the work before.
    #[test]
    fn work_that_this_checkout_forwarded_counts_from_the_start() {
        let world = World::new("own-forward-here-");
        let lane = world.lane("lane");
        commit(&lane, "mine-1");
        git(&world.main, "switch -q --detach");
        git(&world.here, "switch -q main");
        git(&world.here, "merge -q --ff-only lane");
        git(&world.here, "switch -q -c next");
        commit(&world.here, "mine-2");
        git(&world.main, "switch -q main");
        world.merge("next");
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
    }

    /// It may be the same work, and a doubt never favours the task.
    #[test]
    fn a_file_that_was_given_up_counts_if_others_brought_it() {
        let world = World::new("own-both-");
        git(&world.here, "switch -q -c other");
        commit(&world.here, "stray-1");
        commit(&world.here, "both");
        git(&world.here, "rm -q both");
        git(&world.here, "commit -q -m gone");
        commit(&world.main, "both");
        git(&world.here, "switch -q feat");
        commit(&world.here, "mine-1");
        world.merge("feat");
        assert_eq!(world.files(), ["both", "mine-1"]);
        let page = crate::review::of_task(&world.task).unwrap();
        assert!(page.contains("What changed: 2 files, +2 -0"), "{page}");
        assert!(page.contains(" -- both`"), "{page}");
    }

    /// What came after such a start is counted from where the two parted.
    #[test]
    fn a_start_that_was_amended_away_leaves_what_came_since() {
        let mut world = World::new("own-rebased-");
        commit(&world.here, "before");
        world.next_task();
        git(&world.here, "commit -q --amend -m again");
        commit(&world.main, "theirs-1");
        git(&world.here, "switch -q --detach main");
        assert_eq!(world.files(), ["theirs-1"]);
    }

    /// The checkout did nothing itself and is on what the default branch holds now: the work was done elsewhere.
    #[test]
    fn where_nothing_is_known_everything_since_the_start_counts() {
        let mut world = World::new("own-nothing-");
        commit(&world.main, "theirs-1");
        git(&world.here, "merge -q --ff-only main");
        assert!(world.counts_from_the_start());
        // What was committed here before the start says nothing of the task, and a task may be older than that.
        world.task.created = days_ago(1);
        assert!(world.counts_from_the_start());
    }

    #[test]
    fn a_log_that_does_not_tell_all_counts_from_the_start() {
        // A log that has lost a line, one whose times go back, and one that has lost its beginning.
        let mut world = World::new("own-log-");
        commit(&world.here, "mine-1");
        world.merge("feat");
        commit(&world.main, "theirs-1");
        git(
            &world.here,
            &format!("switch -q -c other {}", world.task.base),
        );
        commit(&world.here, "mine-2");
        world.merge("other");
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
        let file = world.here.join(".git/logs/HEAD");
        let whole = std::fs::read_to_string(&file).unwrap();
        let (before, rest) = whole.split_once("commit: mine-1\n").unwrap();
        let (before, line) = before.rsplit_once('\n').unwrap();
        std::fs::write(&file, format!("{before}\n{rest}")).unwrap();
        assert!(world.counts_from_the_start());
        let (who, _) = line.split_once("> ").unwrap();
        let dated = format!("{before}\n{who}> 1 +0000\tcommit: mine-1\n{rest}");
        std::fs::write(&file, dated).unwrap();
        assert!(world.counts_from_the_start());
        // A log may begin later than the task: with the checkout, or with the first time that left the start.
        world.task.created = days_ago(29);
        let made = whole.find('\n').unwrap() + 1;
        let moved = whole.find(&format!("{} {}", world.task.base, world.task.base));
        for (from, reaches) in [(0, true), (made, false), (moved.unwrap(), true)] {
            std::fs::write(&file, &whole[from..]).unwrap();
            assert_eq!(world.counts_from_the_start(), !reaches, "{from}");
        }
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
        // After thirty days git drops what a branch gave up, and the rest of the log looks whole.
        world.task.created = days_ago(31);
        assert!(world.counts_from_the_start());
        world.task.created = days_ago(1);

        // Work that went on in a copy of the repository: a run was on a commit that is not in this one.
        let copy = world.home.dir.path().join("copy");
        git(&world.here, &format!("clone -q . {}", copy.display()));
        commit(&copy, "mine-3");
        world.run(&copy);
        assert!(world.counts_from_the_start());
    }
}
