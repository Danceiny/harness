//! What a task changed in a repository, told apart from what others merged meanwhile.
//!
//! As long as a branch has commits the default branch does not, the point where the two parted says
//! where its change begins. The merge takes that point away: the default branch now holds the work,
//! nothing lies between them, and all that anybody merged since the task began looks like its own.
//! What still tells the two apart is where the commits were made. Git keeps a log of every commit
//! `HEAD` has stood on in a checkout, and the default branch has, for each of them, the merge that
//! took it in. A piece of the work is what such a commit has over the default branch as it stood
//! just before that merge, so a task answers for the same files the day after a merge as the day
//! before it, and for those of all its pull requests.
//!
//! A doubt never favours the task. Where the log does not reach back to its start, where it
//! committed on the default branch itself, or where nothing at all is known of its work, everything
//! since it began counts ([`tasks::change_base`]).
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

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
}

impl Piece {
    fn files(&self, repo: &Path) -> Option<Vec<String>> {
        match &self.to {
            Some(to) => util::git_files_between(repo, &self.from, to),
            None => util::git_changed_files(repo, &self.from),
        }
    }
}

/// The pieces a task's change in `repo` is made of: the checkout as it stands, or, once the default branch holds
/// that, what was merged, and after it the checkout if anything there is not committed.
pub fn pieces(repo: &Path, task: &Task) -> Vec<Piece> {
    let _once = util::Reading::begin();
    merged(repo, task).unwrap_or_else(|| {
        let from = tasks::change_base(repo, task);
        vec![Piece { from, to: None }]
    })
}

/// Every path the task changed in `repo`, the uncommitted and the new ones among them. None when git
/// cannot say.
pub fn files(repo: &Path, task: &Task) -> Option<Vec<String>> {
    let _once = util::Reading::begin();
    let mut found = BTreeSet::new();
    for piece in pieces(repo, task) {
        found.extend(piece.files(repo)?);
    }
    Some(found.into_iter().collect())
}

/// [`pieces`], once the default branch holds `HEAD`. None while it does not, and where the task's own
/// work cannot be told from what others did.
fn merged(repo: &Path, task: &Task) -> Option<Vec<Piece>> {
    let configured = Project::new(repo)
        .config()
        .map(|config| config.project.base.clone())
        .unwrap_or_default();
    let (main, parted) = util::git_default_branch(repo, &configured)?;
    let start = tasks::began_at(repo, task);
    if start.is_empty() || start == parted || parted != util::git_head(repo) {
        return None;
    }
    let head = parted;
    let since = format!("^{start}");
    let listed = ask(repo, &["rev-list", "--parents", &main, &since, "--"])?;
    let gained = Gained::read(&listed);
    let log = Log::read(repo, task, &start)?;
    // Work done beside this checkout is not in its log, but what harness ran on it is on the task's record.
    let place = paths::place(repo);
    let ran: BTreeSet<String> = claims::projects(task)
        .iter()
        .filter(|project| paths::place(&project.root) == place)
        .flat_map(|project| evidence::entries(project, 0, &task.id))
        .filter_map(|row| Some(row.get("head")?.as_str()?.to_string()))
        .filter(|commit| commit.len() >= 7)
        .collect();

    // The task's own commits, by the merge that brought them in.
    let mut own: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for (commit, by) in &gained.by {
        let here = log.here.get(*commit);
        if commit == by {
            // Committed on the default branch itself, where nothing marks it off from what others did.
            if here == Some(&true) {
                return None;
            }
        } else if here.is_some() {
            own.entry(by).or_default().insert(commit);
        } else if *commit == head || ran.iter().any(|ran| commit.starts_with(ran)) {
            // Nobody wrote down where that work ended, so all that was merged with it counts.
            let with = gained.parents[by][1..].iter();
            let with = with.filter(|tip| gained.by.get(*tip) == Some(by));
            own.entry(by).or_default().extend(with);
        }
    }

    // From where a tip left the default branch, or from where the task began if that is later. Where
    // neither came after the other, from where it left, as before the merge.
    let piece = |tip: &str, main: &str| {
        let bases = ask(repo, &["merge-base", "--all", tip, main, &start])?;
        let left = bases.lines().find(|base| *base != start);
        let from = left.or(bases.lines().next())?.to_string();
        let to = Some(tip.to_string());
        Some(Piece { from, to })
    };
    let mut out = Vec::new();
    for by in &gained.line {
        for tip in own
            .get(by)
            .map(|commits| gained.newest(commits))
            .unwrap_or_default()
        {
            out.push(piece(tip, gained.parents[by][0])?);
        }
    }
    // A branch that was worked on here and left, and that the default branch does not hold, may have been
    // squashed into it.
    let elsewhere = |tip: &&String| !gained.by.contains_key(tip.as_str());
    for tip in log.left.iter().filter(elsewhere) {
        let one = piece(tip, &main)?;
        // Unless it holds only what was there before the task.
        if one.from != *tip {
            out.push(one);
        }
    }
    // So may what a rebase or a reset took off a branch, and what the task ran on in another checkout. That is
    // mostly there again in other commits, so it counts for a file that nothing else has. Git fails on a commit
    // that is not in this repository, or not any more, and that is one more doubt.
    let unknown = |ran: &&String| {
        let gained = gained.by.keys().copied().chain([start.as_str()]);
        let mut known = gained.chain(log.here.keys().map(String::as_str));
        !known.any(|commit| commit.starts_with(ran.as_str()))
    };
    let undone = log.undone.iter().filter(elsewhere);
    let lost: Vec<&str> = undone
        .chain(ran.iter().filter(unknown))
        .map(String::as_str)
        .collect();
    if !lost.is_empty() {
        let mut known = HashSet::new();
        for piece in &out {
            known.extend(piece.files(repo)?);
        }
        let mut args = vec!["log", "-z", "--no-merges", "--no-renames", "--name-only"];
        args.push("--format=%x01%S");
        args.extend(&lost);
        args.extend(["--not", &main, &start, "--"]);
        let said = ask(repo, &args)?;
        let (mut tip, mut counted) = ("", HashSet::new());
        for word in said.split('\0').map(|word| word.trim_start_matches('\n')) {
            if let Some(from) = word.strip_prefix('\u{1}') {
                tip = from;
            } else if !word.is_empty() && known.insert(word.to_string()) && counted.insert(tip) {
                out.push(piece(tip, &main)?);
            }
        }
    }
    // Nothing is known of the task's work: it may have been done where nobody kept a record.
    if out.is_empty() {
        return None;
    }
    if !util::git_changed_files(repo, &head)?.is_empty() {
        out.push(Piece {
            from: head,
            to: None,
        });
    }
    Some(out)
}

fn ask(repo: &Path, args: &[&str]) -> Option<String> {
    let (code, said, _) = util::git_ask(repo, args);
    (code == 0).then_some(said)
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

    /// Those of `commits`, all brought in by one merge, that none of the others came after.
    fn newest(&self, commits: &BTreeSet<&'a str>) -> Vec<&'a str> {
        let mut older = HashSet::new();
        for commit in commits {
            let mut waiting = self.parents[commit].clone();
            while let Some(at) = waiting.pop() {
                if self.by.get(at) == self.by.get(commit) && older.insert(at) {
                    waiting.extend(&self.parents[at]);
                }
            }
        }
        commits
            .iter()
            .copied()
            .filter(|commit| !older.contains(commit))
            .collect()
    }
}

/// What git's log of `HEAD` in this checkout has of the time since the task began.
struct Log {
    /// The commits its branches were put on: made here (true), or made elsewhere and taken over.
    here: HashMap<String, bool>,
    /// Where the branches ended that were worked on here, left, and not taken up again.
    left: Vec<String>,
    /// Where a branch ended when a rebase or a reset put it on a commit that is neither the start nor from here.
    undone: Vec<String>,
}

/// One line of the log: `<from> <to> <name> <<email>> <seconds> <zone>`, a tab, and why.
struct Move<'a> {
    from: &'a str,
    to: &'a str,
    at: i64,
    why: &'a str,
}

impl<'a> Move<'a> {
    fn read(line: &'a str) -> Option<Self> {
        let (who, why) = line.split_once('\t').unwrap_or((line, ""));
        let mut ids = who.split(' ');
        let (from, to) = (ids.next()?, ids.next()?);
        let at = who.rsplit(' ').nth(1)?.parse().ok()?;
        Some(Self { from, to, at, why })
    }
}

impl Log {
    /// None when it does not reach back to the start of the task, or has a gap. Git drops a line after
    /// ninety days, and after thirty when no branch holds its commit any more. It shows in the file, where
    /// a line says what commit it came from, and not in what `git reflog` prints. None as well when its
    /// times go back, since they say where in it the task began and a commit can be given any date.
    fn read(repo: &Path, task: &Task, start: &str) -> Option<Self> {
        let began = util::parse_iso(&task.created).ok()?.timestamp();
        let file = gitdir::of(repo).ok()??.own.join("logs/HEAD");
        let text = String::from_utf8_lossy(&std::fs::read(file).ok()?).into_owned();
        let moves: Vec<Move> = text.lines().map(Move::read).collect::<Option<_>>()?;
        // So many lines are from before the task. Where there are none, the checkout was made after it, or had
        // not moved until then.
        let earlier = moves.partition_point(|one| one.at < began);
        let first = moves.first()?.from;
        let reaches = earlier > 0 || first == start || first.bytes().all(|digit| digit == b'0');
        let mut two = moves[earlier.saturating_sub(1)..].windows(2);
        let whole = two.all(|two| two[0].to == two[1].from);
        if !reaches || !whole || !moves.is_sorted_by_key(|one| one.at) {
            return None;
        }
        let (mut here, mut branches) = (HashMap::new(), BTreeMap::new());
        let (mut left, mut undone) = (Vec::new(), Vec::new());
        for Move { from, to, why, .. } in &moves[earlier..] {
            let (action, detail) = why.split_once(": ").unwrap_or((why, ""));
            let names = detail
                .strip_prefix("moving from ")
                .filter(|_| action == "checkout");
            let names = names.and_then(|names| names.split_once(" to "));
            if let Some((old, new)) = names.filter(|(old, new)| old != new) {
                // Taken up again. Elsewhere than where it was left, it is another branch by the same name.
                left.extend(branches.remove(new).filter(|tip| tip != to));
                if here.contains_key(*from) {
                    branches.insert(old, from.to_string());
                }
                continue;
            }
            let steps = ["(start)", "(reset)", "(abort)", "(finish)"];
            let rebased = steps.iter().any(|step| action.ends_with(step));
            let pulled = action.starts_with("merge ") || action.starts_with("pull");
            let forwarded = pulled && detail == "Fast-forward";
            if from == to {
                // Nothing moved.
            } else if !(rebased || forwarded || matches!(action, "reset" | "checkout" | "branch")) {
                here.insert(to.to_string(), true);
            } else {
                let gave_up = here.contains_key(*to) || *to == start;
                if !forwarded && here.contains_key(*from) && !gave_up {
                    undone.push(from.to_string());
                }
                if !rebased {
                    here.entry(to.to_string()).or_insert(false);
                }
            }
        }
        left.extend(branches.into_values());
        Some(Self { here, left, undone })
    }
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

        /// Another task begins in this checkout. The log has whole seconds, so that takes one.
        fn next_task(&mut self) {
            std::thread::sleep(std::time::Duration::from_millis(1100));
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
            pieces(&self.here, &self.task) == [Piece { from, to: None }]
        }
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

        // The next task in this checkout answers for none of that.
        world.next_task();
        commit(&world.here, "other-1");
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
        world.merge("feat");
        commit(&world.main, "theirs-2");
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
        git(&world.here, "switch -q -c next main");
        assert_eq!(world.files(), ["mine-1", "mine-2"]);
        assert_eq!(pieces(&world.here, &world.task).len(), 1);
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
        // before the merge, and it is after it.
        commit(&world.main, "theirs-2");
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
        // This one is taken over: the branch of the task goes on from it.
        commit(&second, "mine-3");
        git(&world.here, "merge -q --ff-only second");
        world.merge("feat");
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

    #[test]
    fn what_cannot_be_told_apart_counts_from_the_start() {
        // Work that went onto the default branch itself, here by a fast-forward.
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
        drop(world);

        // A checkout that did nothing itself, on what the default branch holds now: the work was done elsewhere.
        let mut world = World::new("own-nothing-");
        commit(&world.main, "theirs-1");
        git(&world.here, "merge -q --ff-only main");
        assert!(world.counts_from_the_start());
        // What was committed here before the start says nothing of the task, and a task may be older than that.
        world.task.created = "2020-01-01T00:00:00Z".to_string();
        assert!(world.counts_from_the_start());
        drop(world);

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
        world.task.created = "2020-01-01T00:00:00Z".to_string();
        let made = whole.find('\n').unwrap() + 1;
        let moved = whole.find(&format!("{} {}", world.task.base, world.task.base));
        for (from, reaches) in [(0, true), (made, false), (moved.unwrap(), true)] {
            std::fs::write(&file, &whole[from..]).unwrap();
            assert_eq!(world.counts_from_the_start(), !reaches, "{from}");
        }
        assert_eq!(world.files(), ["mine-1", "mine-2"]);

        // Work that went on in a copy of the repository: a run was on a commit that is not in this one.
        let copy = world.home.dir.path().join("copy");
        git(&world.here, &format!("clone -q . {}", copy.display()));
        commit(&copy, "mine-3");
        world.run(&copy);
        assert!(world.counts_from_the_start());
    }
}
