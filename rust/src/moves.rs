//! A task whose work is in another checkout than the one it was made in: `harness task move --here`.
//!
//! A task records where its work is, and where that work began, when it is made. Often that is the main
//! checkout, and the work is then done in a linked worktree. From then on the generic items read the wrong
//! directory: what others merge there, and what they leave uncommitted, count as this task's change, and
//! it can never close.
//!
//! Moving a task changes what it is checked on, so it must not be a way past a check:
//!
//! - it goes only to another checkout of the same repository ([`counterpart`]);
//! - where the work starts is read from the history, never taken from anybody ([`start`]);
//! - what the task was measured from until then stays on its record, whole ([`Move::was`]);
//! - what counted there and does not here is named, and takes a reason ([`behind`]);
//! - whoever checks, reads or closes the task afterwards sees that it moved ([`Move::parts`]).
//!
//! A checkout can also go away: harness gives a worktree back when its lease runs out, and nothing of the task
//! could be checked there any more. Then it goes along with whoever takes it up in another checkout
//! ([`follow`]). There it still counts from where it began, and it goes to none that lacks its work.
mod behind;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::bail;
use crate::paths::{self, Project};
use crate::tasks::{self, Baseline, Task};
use crate::util::{self, Result};
use crate::{auth, journal, lanes};
use behind::{behind, lacking, tips, Behind};

/// How many commits the record names of what stays behind, and how many files. An old checkout can hold thousands.
const NAMED: usize = 40;
/// …and how much of it one line shows.
const SHOWN: usize = 5;

/// What a task was measured from in one checkout, as its record had it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Measure {
    pub root: String,
    /// The checkout `root` was in, as [`paths::checkout`] names it.
    pub checkout: String,
    pub branch: String,
    pub base: String,
    /// Where the checkout stood when the task left it: `git log <base>..<head>` is what counted there.
    pub head: String,
    pub baselines: Vec<Baseline>,
    /// How many files counted as the task's change; None when git could not say.
    pub files: Option<usize>,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

/// One time a task was measured anew. Like a waiver it changes what done means, so it is kept.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Move {
    pub at: String,
    pub by: String,
    /// The agent session that moved it, where that is known.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub session: String,
    /// Why what was left behind need not count, in the words of whoever moved the task.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// What the task was measured from until then.
    pub was: Measure,
    pub root: String,
    pub branch: String,
    /// Where the work starts from then on.
    pub base: String,
    /// The default branch that start was read from. Empty on the default branch itself, where it is
    /// where the task began.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub trunk: String,
    pub files: Option<usize>,
    /// Commits that counted there, had come in from elsewhere, and are on the default branch.
    pub others: usize,
    /// Everything else that counted there and does not here: commits, then files.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<String>,
    /// How many more there are than `left` names.
    #[serde(skip_serializing_if = "is_zero")]
    pub left_more: usize,
    /// Repositories below the root that were checked there, and that this checkout does not have.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub absent: Vec<String>,
    /// The items that stood open there when the task was last checked.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<String>,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// A commit as the lines about a move show it. A task that began before there was any has none to start from.
pub fn short(commit: &str) -> &str {
    match commit {
        "" => "the first commit",
        commit => &commit[..commit.len().min(12)],
    }
}

fn branch(name: &str) -> &str {
    match name {
        "" | "HEAD" => "no branch",
        name => name,
    }
}

/// The first few of `lines` in one, and how many there are besides: the rest of them, and `more`.
fn few(lines: &[String], more: usize) -> String {
    let shown = lines[..lines.len().min(SHOWN)].join(", ");
    match lines.len().saturating_sub(SHOWN) + more {
        0 => shown,
        more => format!("{shown} (+{more} more)"),
    }
}

impl Move {
    /// What moved, what it counts now and what it no longer does: a line for each.
    pub fn parts(&self) -> Vec<String> {
        let start = match self.trunk.as_str() {
            "" => format!("{}, where the task began", short(&self.base)),
            trunk => format!("{}, where it left {trunk}", short(&self.base)),
        };
        let before = format!(
            "{}, counted from {}",
            branch(&self.was.branch),
            short(&self.was.base)
        );
        let after = format!("{}, counted from {start}", branch(&self.branch));
        let mut parts = vec![if self.was.root == self.root {
            format!(
                "measured again in {}: {after} (before: {before})",
                self.root
            )
        } else {
            format!(
                "from {} ({before}) to {} ({after})",
                self.was.root, self.root
            )
        }];
        let count = |files: Option<usize>| match files {
            Some(1) => "1 file".to_string(),
            Some(files) => format!("{files} files"),
            None => "an unknown number of files".to_string(),
        };
        let mut counts = format!(
            "its change is {}, and was {}",
            count(self.files),
            count(self.was.files)
        );
        if self.others > 0 {
            counts += &format!(
                "; {} other commit(s) on the default branch no longer count",
                self.others
            );
        }
        parts.push(counts);
        if !self.left.is_empty() {
            let left = few(&self.left, self.left_more);
            parts.push(format!("left behind: {left}"));
        }
        if !self.absent.is_empty() {
            parts.push(format!(
                "not in this checkout, so not checked any more: {}",
                self.absent.join(", ")
            ));
        }
        if !self.why.is_empty() {
            parts.push(format!("the reason given: {}", self.why));
        }
        if !self.open.is_empty() {
            parts.push(format!(
                "open there when last checked: {}",
                self.open.join(", ")
            ));
        }
        parts
    }

    /// [`Move::parts`] in one line.
    pub fn line(&self) -> String {
        self.parts().join("; ")
    }

    /// What whoever took the task up is told when it came along ([`follow`]).
    pub fn followed(&self) -> String {
        format!(
            "Moved here: {}. Its change still counts from where it began ({}).",
            self.left.join("; "),
            short(&self.base)
        )
    }
}

/// What [`here`] came to.
pub struct Moved {
    pub task: Task,
    /// False when the task was here already and starts where it did: then nothing changed.
    pub moved: bool,
    /// It is in hand in this checkout, and in no other.
    pub held: bool,
}

/// Give `task` to the checkout `cwd` is in, measured from where that checkout's branch left the default
/// branch. Its state stays as it is; a task in hand is in hand here from then on.
///
/// Said again in the same checkout it measures again: a branch that merged the default branch, or the next
/// branch after a merged one, starts somewhere else than the last time.
pub fn here(task: &Task, cwd: &Path, why: &str) -> Result<Moved> {
    // Two at once would start from the same record, and one of the two moves would be on none.
    let _alone = util::locked(&tasks::task_dir(&task.id).join("move"), util::LOCK_TIMEOUT)?;
    let mut task = tasks::load(&task.id)?;
    if !tasks::OPEN_STATES.contains(&task.state.as_str()) {
        bail!(
            "{} is {}: only open work can move",
            task.named(),
            task.state
        );
    }
    let root = counterpart(&task, cwd)?;
    if lanes::of(&task.id)?.is_some() {
        bail!(
            "{} works in a lane, in the worktree that lane was given: `harness lane list`",
            task.named()
        );
    }
    let (mut now, trunk) = measured(&task, &root)?;
    let stays = util::realpath(Path::new(&task.root)) == root;
    let mut was = measure_of(&task);
    if stays && was.branch == now.branch && starts(&was) == starts(&now) {
        let held = tasks::get_focus_in(&root) == task.id;
        return Ok(Moved {
            task,
            moved: false,
            held,
        });
    }
    let held = task.state == "active" || tasks::in_hand(&task);
    if let Some(other) = tasks::focused_in(&root)
        .filter(|other| held && other.id != task.id && other.state == "active")
    {
        bail!(
            "{} is in hand in this checkout, and a checkout has one task in hand: finish it or set it aside first",
            other.named()
        );
    }
    let behind = behind(&task, &root, &now, &trunk);
    let why = util::one_line(why, 300);
    let all = behind.left.len() + behind.files.len();
    if all > 0 && why.is_empty() {
        bail!("{}", ask(&task, &behind));
    }
    for known in &mut now.baselines {
        // What stays behind there was work: here it is not untouched either.
        known.begun |= behind.touched.contains(&known.path);
    }
    let left = behind.left.into_iter().take(NAMED);
    let left: Vec<String> = left.chain(behind.files.into_iter().take(NAMED)).collect();

    let mover = mover();
    let from = PathBuf::from(&task.root);
    was.files = count(&from, &task);
    let mut entry = Move {
        at: util::iso(util::now()),
        by: tasks::me().unwrap_or_default(),
        session: mover.clone(),
        why,
        root: now.root.clone(),
        branch: now.branch.clone(),
        base: now.base.clone(),
        trunk,
        others: behind.others,
        left_more: all - left.len(),
        left,
        absent: behind.absent,
        open: open_items(&from, &task),
        was,
        ..Move::default()
    };
    if tasks::is_fork(&task) {
        task.checkout = now.checkout.clone();
    }
    task.root = now.root;
    task.branch = now.branch;
    task.base = now.base;
    task.baselines = now.baselines;
    entry.files = count(&root, &task);
    let said = entry.line();
    tasks::note(&mut task, &format!("moved: {said}"));
    task.moves.push(entry);
    if held && !mover.is_empty() {
        // As on `task focus`: a session that only its hook knows leaves the task unclaimed.
        task.session = tasks::task_session();
    }
    tasks::save(&mut task)?;
    if held {
        tasks::clear_focus_for(&task)?;
        tasks::set_focus_in(&root, &task.id)?;
    }
    journal::log(
        "task.move",
        Some(&Project::new(&root)),
        vec![("task", json!(task.id)), ("what", json!(said))],
    );
    Ok(Moved {
        task,
        moved: true,
        held,
    })
}

/// The session that moves a task. Not every tool tells a shell which session runs it. Its hook noted the process
/// instead.
fn mover() -> String {
    match tasks::task_session() {
        session if session.is_empty() => {
            auth::noted_session().map_or_else(String::new, |(_, session)| session)
        }
        session => session,
    }
}

/// Take `task` along to the checkout `cwd` is in when its own is gone, and say whether it went.
///
/// Nobody has to answer for what stays behind, as on [`here`], because nothing is shed: the task counts from where
/// it began, as before, and it stays where it was as long as this checkout lacks some of its work.
pub(crate) fn follow(task: &mut Task, cwd: &Path) -> Result<bool> {
    if !is_gone(task) || !is_elsewhere(task, cwd) {
        return Ok(false);
    }
    let root = counterpart(task, cwd)?;
    if !lacking(task, &root).is_empty() {
        return Ok(false);
    }
    let mut left = vec![format!(
        "{} is gone, with anything that was not committed there",
        task.root
    )];
    left.extend(untold(task, &root));
    let was = measure_of(task);
    for known in &mut task.baselines {
        let repo = below(&root, &known.path);
        known.begun = true;
        known.place = paths::place(&repo);
        known.branch = util::git_branch(&repo);
        // They tell of the files that lay in the old checkout. What was agreed on for the task stays.
        for key in ["git_snapshot", "initial_untracked_tree", "write_seq"] {
            known.rest.remove(key);
        }
    }
    task.root = root.to_string_lossy().into_owned();
    task.branch = util::git_branch(&root);
    let entry = Move {
        at: util::iso(util::now()),
        by: tasks::me().unwrap_or_default(),
        session: mover(),
        was,
        root: task.root.clone(),
        branch: task.branch.clone(),
        base: task.base.clone(),
        files: count(&root, task),
        left,
        ..Move::default()
    };
    let said = entry.line();
    tasks::note(task, &format!("moved: {said}"));
    task.moves.push(entry);
    tasks::save(task)?;
    journal::log(
        "task.move",
        Some(&Project::new(&root)),
        vec![("task", json!(task.id)), ("what", json!(said))],
    );
    Ok(true)
}

/// What the record says when nothing tells any more what was committed for the task: its branch is gone as well, or
/// it was on none.
fn untold(task: &Task, root: &Path) -> Option<String> {
    let known = task.baselines.iter().find(|known| known.path.is_empty())?;
    if branch_of(root, &known.branch).is_some() || !tips(task, known, root).is_empty() {
        return None;
    }
    Some(match known.branch.as_str() {
        "" | "HEAD" => "what was committed there, on no branch, cannot be told".to_string(),
        name => format!("what was committed on {name}, which is gone too, cannot be told"),
    })
}

fn measure_of(task: &Task) -> Measure {
    let root = Path::new(&task.root);
    let mut measure = Measure {
        root: task.root.clone(),
        branch: task.branch.clone(),
        base: task.base.clone(),
        baselines: task.baselines.clone(),
        ..Measure::default()
    };
    if stands(task, "") {
        measure.checkout = paths::checkout(root);
        measure.head = util::git_head(root);
    }
    measure
}

/// Where the work starts, by repository.
fn starts(measure: &Measure) -> BTreeMap<&str, &str> {
    let known = measure.baselines.iter();
    let mut starts: BTreeMap<&str, &str> = known
        .map(|known| (known.path.as_str(), known.head.as_str()))
        .collect();
    starts.entry("").or_insert(&measure.base);
    starts
}

fn count(root: &Path, task: &Task) -> Option<usize> {
    if !stands(task, "") {
        return None;
    }
    let files = tasks::changed_files(root, task).ok().flatten();
    // Below the top of its repository a root has no baseline of its own to count from.
    let files = files.or_else(|| util::git_changed_files(root, &tasks::change_base(root, task)));
    files.map(|files| files.len())
}

fn open_items(root: &Path, task: &Task) -> Vec<String> {
    let last = tasks::last_verdicts(root, task).unwrap_or_default();
    let results = last["results"].as_array().cloned().unwrap_or_default();
    let open = results.iter().filter(|item| item["status"] == "fail");
    open.filter_map(|item| item["id"].as_str().map(String::from))
        .collect()
}

// --- which checkout ----------------------------------------------------------------------------------------

/// The directory in `cwd`'s checkout that stands where the task's root stands in its own. An error when
/// the two are not checkouts of one repository: a clone has a history of its own, and nothing there says
/// what became of the work here.
fn counterpart(task: &Task, cwd: &Path) -> Result<PathBuf> {
    paths::settled(cwd)?;
    let Some(top) = util::git_toplevel(cwd).map(|top| util::realpath(&top)) else {
        bail!(
            "{} is in no git checkout: run this in the checkout the work is in",
            cwd.display()
        );
    };
    if !task.workspace.is_empty() || !tasks::workspace_of(&top).is_empty() {
        bail!(
            "in a LayerFS workspace taking a task up moves it: `harness task focus {}`",
            task.id
        );
    }
    let from = Path::new(&task.root);
    paths::settled(from)?;
    let place = place_of(task);
    let old = util::git_toplevel(from).filter(|_| stands(task, ""));
    let within = old.and_then(|old| {
        let within = util::realpath(from);
        let within = within.strip_prefix(util::realpath(&old));
        within.map(Path::to_path_buf).ok()
    });
    let within = within.unwrap_or_default();
    if place.is_empty() {
        let why = if from.is_dir() {
            "which is no git checkout: there is no other checkout of it to move to"
        } else {
            "which is gone, and its record does not say which repository that was of: put a checkout back \
             there (`git worktree add`), then move the task"
        };
        bail!("{} works in {}, {why}", task.named(), task.root);
    }
    if place != paths::place(&top) {
        bail!(
            "{} works in {}, and {} is a checkout of another repository. A task moves only between the \
             checkouts of one repository (`git worktree list`); a clone is a repository of its own",
            task.named(),
            task.root,
            top.display()
        );
    }
    let root = below(&top, &within);
    if !root.is_dir() {
        bail!(
            "{} works in {} of its repository, and this checkout has no such directory",
            task.named(),
            within.display()
        );
    }
    Ok(root)
}

/// The repository the task works in, as [`paths::place`] names it. When the checkout is gone, the record still
/// says which one it was of.
fn place_of(task: &Task) -> String {
    if stands(task, "") {
        return paths::place(Path::new(&task.root));
    }
    let known = task.baselines.iter().find(|known| known.path.is_empty());
    known.map(|known| known.place.clone()).unwrap_or_default()
}

/// Whether the task's checkout of the repository at `path` below its root is still there.
///
/// Of a worktree that was removed a directory can be left. Where that lies in another checkout, git answers for
/// the other one.
fn stands(task: &Task, path: &str) -> bool {
    let dir = below(Path::new(&task.root), path);
    if task.baselines.iter().any(|known| known.path == path) {
        return tasks::is_repo_root(&dir);
    }
    util::git_toplevel(&dir).is_some()
}

/// Whether the folder the task works in is gone. One that lost the checkout it was counts as gone: git answers there
/// for whatever lies around it, or not at all. Not while that cannot be told, nor for a LayerFS Workspace, which is
/// only mounted somewhere else.
fn is_gone(task: &Task) -> bool {
    let root = Path::new(&task.root);
    if task.root.is_empty() || !task.workspace.is_empty() || paths::settled(root).is_err() {
        return false;
    }
    let was_checkout = task.baselines.iter().any(|known| known.path.is_empty());
    !root.is_dir() || was_checkout && !stands(task, "")
}

/// `path` below `root`; `root` itself, and no slash after it, when there is none.
fn below(root: &Path, path: impl AsRef<Path>) -> PathBuf {
    match path.as_ref().as_os_str().is_empty() {
        true => root.to_path_buf(),
        false => root.join(path),
    }
}

// --- where the work starts ---------------------------------------------------------------------------------

/// The commit the work in a checkout starts from, and the branch that says so.
struct Start {
    commit: String,
    trunk: String,
}

/// Where the work in `repo` starts: where its branch left the default branch.
///
/// Once the default branch has all of it, that point is the branch's own last commit and the work would
/// be nothing. The merge that brought it in still says what it was held against. On the default branch
/// itself nothing was ever left, so the work starts where the task `began`: a task cannot shed what it
/// pushed there by going away and coming back.
fn start(repo: &Path, began: &str) -> Result<Start> {
    let head = util::git_head(repo);
    if head.is_empty() {
        bail!("nothing is committed in {} yet", repo.display());
    }
    let Some(trunk) = trunk(repo) else {
        bail!(
            "git knows no default branch in {}, so where the work left it cannot be told: fetch it \
             (`git fetch origin`), or name it, `base` under `[project]` in .harness/project.toml",
            repo.display()
        );
    };
    let name = plain(&trunk).to_string();
    let (_, own, _) = util::git_ask(repo, &["symbolic-ref", "--quiet", "HEAD"]);
    if !own.is_empty() && same_name(&own, &trunk) {
        let commit = common(repo, began, &head);
        // Before there was any commit there was nothing to begin from, and all of it counts.
        if commit.is_empty() && !began.is_empty() {
            bail!(
                "{} is on the default branch, and where the task began is not in its history",
                repo.display()
            );
        }
        return Ok(Start {
            commit,
            trunk: String::new(),
        });
    }
    let left = common(repo, &head, &trunk);
    if left.is_empty() {
        bail!(
            "the branch in {} and {name} have no commit in common",
            repo.display()
        );
    }
    let merged = (left == head).then(|| merge_of(repo, &head, &trunk));
    let before = merged.flatten().map(|merge| format!("{merge}^1"));
    let commit = before
        .map(|side| common(repo, &head, &side))
        .filter(|commit| !commit.is_empty())
        .unwrap_or(left);
    Ok(Start {
        commit,
        trunk: name,
    })
}

/// The default branch, by its full name.
///
/// The name in the project's settings counts when it is a branch: a commit there would let anybody pick
/// where the work starts. So does a branch only this machine has, wherever the repository knows a remote's.
fn trunk(repo: &Path) -> Option<String> {
    let config = Project::new(repo).config().ok().cloned();
    let configured = config.map(|config| config.project.base).unwrap_or_default();
    let named = util::git_default_branches(repo, &configured);
    let found: Vec<String> = named
        .iter()
        .filter_map(|name| {
            let shared = format!("refs/remotes/origin/{}", name.trim_start_matches("origin/"));
            branch_ref(repo, &shared).or_else(|| branch_ref(repo, name))
        })
        .collect();
    let remote = found.iter().find(|name| name.starts_with("refs/remotes/"));
    remote.or(found.first()).cloned()
}

/// A branch without what says that it is one: `origin/main`, `main`.
fn plain(full: &str) -> &str {
    let name = full.strip_prefix("refs/remotes/");
    name.or(full.strip_prefix("refs/heads/")).unwrap_or(full)
}

/// The full name of the branch `name` stands for, this repository's or a remote's. None for a commit, a tag,
/// `HEAD`, and a name git does not know.
fn branch_ref(repo: &Path, name: &str) -> Option<String> {
    if name.is_empty() || name.starts_with('-') {
        return None;
    }
    let words = [
        "rev-parse",
        "--verify",
        "--quiet",
        "--symbolic-full-name",
        name,
    ];
    let (code, out, _) = util::git_ask(repo, &words);
    let branch = out.starts_with("refs/heads/") || out.starts_with("refs/remotes/");
    (code == 0 && branch).then_some(out)
}

/// The full name of the branch a record calls `name`: this repository's, else the remote's. None when it was on no
/// branch: then the record says `HEAD`, and the remote's `HEAD` is its default branch.
fn branch_of(repo: &Path, name: &str) -> Option<String> {
    if matches!(name, "" | "HEAD") {
        return None;
    }
    let places = ["refs/heads/", "refs/remotes/origin/"];
    let found = places.map(|place| branch_ref(repo, &format!("{place}{name}")));
    found.into_iter().flatten().next()
}

/// Whether two full names are one branch, here and on a remote.
fn same_name(own: &str, trunk: &str) -> bool {
    let own = own.trim_start_matches("refs/heads/");
    match trunk.strip_prefix("refs/remotes/") {
        Some(remote) => remote
            .split_once('/')
            .is_some_and(|(_, branch)| branch == own),
        None => trunk.trim_start_matches("refs/heads/") == own,
    }
}

/// The commit two lines of work last had in common; empty when there is none.
fn common(repo: &Path, one: &str, other: &str) -> String {
    if one.is_empty() || other.is_empty() {
        return String::new();
    }
    let (code, out, _) = util::git_ask(repo, &["merge-base", one, other]);
    if code == 0 {
        out
    } else {
        String::new()
    }
}

/// The merge that brought `head` into `trunk`: the first commit of the default branch's own line that has it.
fn merge_of(repo: &Path, head: &str, trunk: &str) -> Option<String> {
    let since = format!("{head}..{trunk}");
    let line = commits(repo, &["--first-parent", &since])?;
    let with: BTreeSet<String> = commits(repo, &["--ancestry-path", &since])?
        .into_iter()
        .collect();
    line.into_iter()
        .rev()
        .find(|commit| with.contains(commit.as_str()))
}

fn commits(repo: &Path, of: &[&str]) -> Option<Vec<String>> {
    let words = [&["rev-list"][..], of, &["--"][..]].concat();
    let (code, out, _) = util::git_ask(repo, &words);
    (code == 0).then(|| out.lines().map(String::from).collect())
}

/// What the task is measured from once it works in `root`, and the default branch that says so.
fn measured(task: &Task, root: &Path) -> Result<(Measure, String)> {
    let first = task.moves.first().map(|first| &first.was);
    let (base, known) = match first {
        Some(first) => (&first.base, &first.baselines),
        None => (&task.base, &task.baselines),
    };
    // Where the task itself began in a repository, however often it moved since.
    let began = |path: &str| {
        let head = known.iter().find(|known| known.path == path);
        head.map(|known| known.head.clone())
            .filter(|head| !head.is_empty())
            .unwrap_or_else(|| {
                if path.is_empty() {
                    base.clone()
                } else {
                    String::new()
                }
            })
    };
    let begins = start(root, &began(""))?;
    let mut baselines = Vec::new();
    for path in tasks::repo_paths(root) {
        let repo = below(root, &path);
        let head = if path.is_empty() {
            begins.commit.clone()
        } else {
            // A submodule starts from the commit the repository around it had there.
            let held = submodule_at(root, &begins.commit, &path);
            let start = held.or_else(|| Some(start(&repo, &began(&path)).ok()?.commit));
            match start.filter(|head| !head.is_empty()) {
                Some(head) => head,
                // With no start on record, all of it counts as this task's.
                None => continue,
            }
        };
        let (code, tree, _) = util::git_ask(&repo, &["rev-parse", &format!("{head}^{{tree}}")]);
        baselines.push(Baseline {
            place: paths::place(&repo),
            head,
            tree: if code == 0 { tree } else { String::new() },
            branch: util::git_branch(&repo),
            begun: begun(task, &path),
            path,
            ..Baseline::default()
        });
    }
    let measure = Measure {
        root: root.to_string_lossy().into_owned(),
        checkout: paths::checkout(root),
        branch: util::git_branch(root),
        base: begins.commit,
        baselines,
        ..Measure::default()
    };
    Ok((measure, begins.trunk))
}

/// The commit `commit` of the repository at `root` records for the submodule at `path`, when that one has it.
fn submodule_at(root: &Path, commit: &str, path: &str) -> Option<String> {
    let (code, out, _) = util::git_ask(root, &["ls-tree", commit, "--", path]);
    let held = out.strip_prefix("160000 commit ")?.split('\t').next()?;
    let known = util::git_ask(
        &root.join(path),
        &["cat-file", "-e", &format!("{held}^{{commit}}")],
    );
    (code == 0 && known.0 == 0).then(|| held.to_string())
}

/// Whether the task had changed the repository at `path` where it was: then it is not untouched here,
/// however clean it looks.
fn begun(task: &Task, path: &str) -> bool {
    let repo = below(Path::new(&task.root), path);
    let known = task.baselines.iter().find(|known| known.path == path);
    known.map_or(path.is_empty(), |known| {
        known.begun
            || !repo.is_dir()
            || util::git_head(&repo) != known.head
            || tasks::uncommitted(&repo).is_none_or(|files| !files.is_empty())
    })
}

/// What to say when something stays behind and nobody said whose it is.
fn ask(task: &Task, behind: &Behind) -> String {
    // The commits all of them: whoever answers for them has to see them.
    let some = |of: &[String], most: usize, what: &str| -> Vec<String> {
        let more = of.len().saturating_sub(most);
        let more = (more > 0).then(|| format!("  (+{more} more {what})"));
        let lines = of.iter().take(most).map(|line| format!("  {line}"));
        lines.chain(more).collect()
    };
    let lines = [
        some(&behind.left, NAMED, "commits"),
        some(&behind.files, 2 * SHOWN, "files"),
    ];
    format!(
        "not moved: this may be the work of {}, and would not be checked here:\n{}\nBring over what still has \
         to be checked: commit it, then merge or cherry-pick it here. For the rest say why it need not be, \
         for the record: `harness task move {} --here --why \"<whose it is, or where it was merged>\"`",
        task.named(),
        lines.concat().join("\n"),
        task.id
    )
}

// --- finding the task --------------------------------------------------------------------------------------

/// The task `harness task move` means when it is not named: the one in hand here, else the only one this
/// session has in hand in another checkout of the repository.
pub fn meant(cwd: &Path) -> Result<Task> {
    if let Some(task) =
        tasks::focused_in(cwd).filter(|task| tasks::OPEN_STATES.contains(&task.state.as_str()))
    {
        return Ok(task);
    }
    let session = tasks::current_session();
    let near = nearby(cwd);
    let own: Vec<&Task> = near
        .iter()
        .filter(|task| !session.is_empty() && task.session == session)
        .collect();
    match own.as_slice() {
        [only] => Ok((*only).clone()),
        _ if near.is_empty() => bail!(
            "no task is in hand in this repository's checkouts: name one, `harness task move <id> --here`"
        ),
        _ => bail!(
            "which task? In hand in the other checkouts of this repository:\n{}\n`harness task move <id> --here`",
            listed(&near)
        ),
    }
}

/// The tasks being worked on in the other checkouts of the repository `cwd` is in: this session's first, then
/// the last touched.
fn nearby(cwd: &Path) -> Vec<Task> {
    if util::git_toplevel(cwd).is_none() {
        return Vec::new();
    }
    let every = tasks::all_tasks().unwrap_or_default();
    let active = every.into_iter().filter(|task| task.state == "active");
    let mut near: Vec<Task> = active.filter(|task| is_elsewhere(task, cwd)).collect();
    let session = tasks::current_session();
    let own = |task: &Task| !session.is_empty() && task.session == session;
    near.sort_by(|one, other| (own(other), &other.updated).cmp(&(own(one), &one.updated)));
    near
}

/// A few of them, a line each. A repository can have dozens in its worktrees, most of them long left.
fn listed(tasks: &[Task]) -> String {
    let lines = tasks.iter().take(SHOWN).map(|task| {
        format!(
            "  {} in {} ({})",
            task.named(),
            task.root,
            branch(&task.branch)
        )
    });
    let more = tasks.len().saturating_sub(SHOWN);
    let more = (more > 0).then(|| format!("  (+{more} more: `harness task list`)"));
    lines.chain(more).collect::<Vec<_>>().join("\n")
}

/// Whether the task is checked in another checkout of the repository `cwd` is in, and could be here. A lane
/// keeps its task in the lane's own worktree.
fn is_elsewhere(task: &Task, cwd: &Path) -> bool {
    let another = || paths::checkout(Path::new(&task.root)) != paths::checkout(cwd);
    task.workspace.is_empty()
        && place_of(task) == paths::place(cwd)
        && (!stands(task, "") || another())
        && lanes::of(&task.id).is_ok_and(|lane| lane.is_none())
}

/// What to tell somebody in `cwd` whose task is checked in another checkout of the repository.
pub fn hint(task: &Task, cwd: &Path) -> Option<String> {
    if !tasks::OPEN_STATES.contains(&task.state.as_str()) {
        return None;
    }
    let elsewhere = || {
        format!(
            "It is checked in {} ({}), not in this checkout. Is the work here? `harness task move {} --here`",
            task.root,
            branch(&task.branch),
            task.id
        )
    };
    gone(task, cwd).or_else(|| is_elsewhere(task, cwd).then(elsewhere))
}

/// What to tell somebody in `cwd` whose task cannot be checked because its folder is gone, and the command that
/// helps. None while the folder is there.
pub fn gone(task: &Task, cwd: &Path) -> Option<String> {
    if !is_gone(task) {
        return None;
    }
    let id = &task.id;
    let lane = lanes::of(id).is_ok_and(|lane| lane.is_some());
    let lacks = match is_elsewhere(task, cwd) {
        true => counterpart(task, cwd).map(|root| lacking(task, &root)).ok(),
        false => None,
    };
    let way = match lacks {
        _ if lane => format!(
            "Its lane can give it back to the checkout it was started from: `harness lane drop {id}`"
        ),
        Some(lacks) if lacks.is_empty() => {
            format!("Taken up here, it moves to this checkout: `harness task focus {id}`")
        }
        Some(lacks) => format!(
            "This checkout lacks some of its work: {}. Taken up in one that has it, the task moves there: \
             `harness task focus {id}`. If that need not be checked, say why: `harness task move {id} --here --why \
             \"<where it was merged>\"`",
            few(&lacks, 0)
        ),
        None if place_of(task).is_empty() => {
            "Its record does not say which repository that was of, if any: put the folder back first (a worktree \
             with `git worktree add`)"
                .to_string()
        }
        None => format!(
            "Taken up in another checkout of its repository, it moves there: `harness task focus {id}`"
        ),
    };
    Some(format!(
        "{} was worked on in {} ({}), which is gone: nothing can be checked there. {way}",
        task.named(),
        task.root,
        branch(&task.branch)
    ))
}

/// What to add when the checkout at `root` is taken away: how the open tasks that are checked there go on. Empty
/// when there are none. Asked before, since a path that is gone is not known for the same one any more.
pub(crate) fn stranded(root: &Path) -> String {
    let root = util::realpath(root);
    let open = |entry: &Value| {
        let state = entry["state"].as_str().unwrap_or_default();
        let at = entry["root"].as_str().filter(|at| !at.is_empty());
        tasks::OPEN_STATES.contains(&state)
            && at.is_some_and(|at| util::realpath(Path::new(at)) == root)
    };
    let book = util::read_json_or(&paths::tasks_dir().join("index.json"), json!({}));
    let book = book.unwrap_or_default();
    let held = book.as_object().into_iter().flatten();
    let ways: Vec<String> = held
        .filter(|(_, entry)| open(entry))
        .map(|(id, _)| format!("`harness task focus {id}`"))
        .collect();
    match ways.as_slice() {
        [] => String::new(),
        ways => format!(
            ". Open work was checked there; taken up in another checkout it moves there: {}",
            few(ways, 0)
        ),
    }
}

/// The same for somebody in `cwd` with no task in hand there: what this repository's other checkouts have.
pub fn hint_without(cwd: &Path) -> Option<String> {
    let near = nearby(cwd);
    (!near.is_empty()).then(|| {
        format!(
            "In hand in the other checkouts of this repository:\n{}\nIs the work here? `harness task move <id> --here`",
            listed(&near)
        )
    })
}

/// The task that `session` moved out of the checkout at `root` and still has in hand where it went.
///
/// A tool often keeps a session in the directory it was started in. Without this, moving the task to the
/// worktree would also let the session stop with it unfinished.
pub fn taken_from(root: &Path, session: &str) -> Option<Task> {
    if session.is_empty() {
        return None;
    }
    let book = util::read_json_or(&paths::tasks_dir().join("index.json"), json!({})).ok()?;
    let here = paths::checkout(root);
    let moved = |entry: &Value| {
        let from = entry["moved_from"].as_array();
        entry["state"] == "active" && from.is_some_and(|from| from.iter().any(|one| *one == here))
    };
    let known = book.as_object()?.iter().filter(|(_, entry)| moved(entry));
    let mut held = known.filter_map(|(id, _)| tasks::load(id).ok());
    let own = |task: &Task| match task.session.as_str() {
        // Nobody claimed it: then it is the session's that moved it last.
        "" => task
            .moves
            .last()
            .is_some_and(|last| last.session == session),
        claimed => claimed == session,
    };
    held.find(|task| own(task) && !tasks::in_checkout(task, root))
}

/// The checkouts a task moved out of, for the index of tasks.
pub fn origins(task: &Task) -> Vec<&str> {
    let from = task.moves.iter().map(|one| one.was.checkout.as_str());
    let mut from: Vec<&str> = from.filter(|checkout| !checkout.is_empty()).collect();
    from.sort_unstable();
    from.dedup();
    from
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::testutil::Home;

    /// An engineer, a repository with a remote, and its main checkout, `main`.
    pub(super) struct Lab {
        pub(super) at: PathBuf,
        pub(super) home: Home,
    }

    impl Lab {
        pub(super) fn new() -> Self {
            let mut home = Home::new("moves-");
            for (key, value) in [
                ("HARNESS_PROJECT", ""),
                ("GIT_CONFIG_NOSYSTEM", "1"),
                ("GIT_CONFIG_GLOBAL", "/dev/null"),
                ("GIT_AUTHOR_NAME", "t"),
                ("GIT_AUTHOR_EMAIL", "t@example.invalid"),
                ("GIT_COMMITTER_NAME", "t"),
                ("GIT_COMMITTER_EMAIL", "t@example.invalid"),
            ] {
                home.set_more(key, value);
            }
            fs::create_dir_all(paths::home()).unwrap();
            fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
            let lab = Self {
                at: util::realpath(home.dir.path()),
                home,
            };
            lab.git("", "init -q --bare -b main remote.git");
            lab.git("", "init -q -b main main");
            lab.git("main", "remote add origin ../remote.git");
            lab.commit("main", "a");
            lab.git("main", "push -q -u origin main");
            lab
        }

        /// What git says in `cwd`. The words of the command are parted by blanks.
        pub(super) fn git(&self, cwd: &str, command: &str) -> String {
            let words: Vec<&str> = command.split(' ').collect();
            let (code, out, error) = util::git(&self.at.join(cwd), &words);
            assert_eq!(code, 0, "git {command} in {cwd}: {error}");
            out
        }

        /// One more commit in `cwd`, named after the file it writes.
        pub(super) fn commit(&self, cwd: &str, file: &str) -> String {
            fs::write(self.at.join(cwd).join(file), file).unwrap();
            self.git(cwd, &format!("add {file}"));
            self.git(cwd, &format!("commit -q -m {file}"));
            self.git(cwd, "rev-parse HEAD")
        }

        /// A linked worktree on a branch of its own, cut from the default branch.
        pub(super) fn worktree(&self, at: &str, branch: &str) -> PathBuf {
            let path = self.at.join(at);
            let add = "worktree add -q --no-track -b";
            self.git(
                "main",
                &format!("{add} {branch} {} origin/main", path.display()),
            );
            path
        }

        pub(super) fn task(&self, root: &Path) -> Task {
            let done = ["It works"];
            tasks::create(
                root,
                Some(root),
                "Add retry",
                "",
                "",
                None,
                false,
                &done,
                &[],
                &[],
                None,
            )
            .unwrap()
        }
    }

    #[test]
    fn the_default_branch_is_one_the_remote_has_and_never_a_commit() {
        let lab = Lab::new();
        let main = lab.at.join("main");
        let commit = lab.commit("main", "b");
        lab.git("main", "tag v1");
        lab.git("main", "branch handy");
        lab.git("main", "push -q origin main:develop");
        fs::create_dir_all(main.join(".harness")).unwrap();
        let named = |base: &str| {
            let settings = format!("[project]\nid = \"demo\"\nbase = \"{base}\"\n");
            fs::write(main.join(".harness/project.toml"), settings).unwrap();
            trunk(&main).unwrap()
        };
        for base in [
            "",
            "main",
            "origin/main",
            "handy",
            "v1",
            "HEAD",
            "HEAD~1",
            "main~1",
            &commit,
            "--all",
        ] {
            assert_eq!(named(base), "refs/remotes/origin/main", "{base:?}");
        }
        assert_eq!(named("develop"), "refs/remotes/origin/develop");
        // Without a remote there are only the branches of this machine.
        lab.git("main", "remote remove origin");
        assert_eq!(named("handy"), "refs/heads/handy");
        assert_eq!(named(&commit), "refs/heads/main");
    }

    #[test]
    fn the_work_starts_where_its_branch_left_the_default_branch() {
        let lab = Lab::new();
        let began = lab.git("main", "rev-parse HEAD");
        let feat = lab.worktree("feat", "feat");
        let starts = || start(&feat, "").unwrap();
        assert_eq!(starts().commit, began, "nothing is done yet");
        assert_eq!(starts().trunk, "origin/main");
        lab.commit("feat", "b");
        let theirs = lab.commit("main", "c");
        lab.git("main", "push -q");
        assert_eq!(starts().commit, began, "others went on");
        lab.git("feat", "merge -q -m current origin/main");
        assert_eq!(starts().commit, theirs, "it took in what others did");
        let last = lab.commit("feat", "d");

        lab.git("main", "merge -q --no-ff -m merged feat");
        lab.git("main", "push -q");
        assert_eq!(starts().commit, theirs, "the default branch has all of it");
        lab.commit("main", "e");
        lab.git("main", "push -q");
        assert_eq!(starts().commit, theirs, "and went on");
        lab.commit("feat", "f");
        assert_eq!(starts().commit, last, "only what came after the merge");

        // On the default branch itself nothing ever left it: the task starts where it began.
        let main = lab.at.join("main");
        let there = start(&main, &began).unwrap();
        assert_eq!((there.commit, there.trunk), (began, String::new()));
        // Begun before there was any commit, all of it counts. A start that is nowhere here is not guessed.
        assert_eq!(start(&main, "").unwrap().commit, "");
        assert!(start(&main, &"1".repeat(40)).is_err());
    }

    #[test]
    fn a_checkout_that_is_gone_can_be_left_with_a_reason() {
        let lab = Lab::new();
        // Agent tools put their worktrees in a directory of the main checkout.
        let old = lab.worktree("main/.trees/old", "old");
        let task = lab.task(&old);
        lab.commit("main/.trees/old", "b");
        lab.git("main", "worktree remove --force .trees/old");
        let new = lab.worktree("new", "new");
        let told = hint(&task, &new).unwrap();
        for part in ["old (old), which is gone", " b. Taken up", "--why"] {
            assert!(told.contains(part), "{part:?}: {told}");
        }
        let said = here(&task, &new, "").err().unwrap().message;
        for part in ["old is gone", " b\n", "--why"] {
            assert!(said.contains(part), "{part:?}: {said}");
        }
        assert_eq!(tasks::load(&task.id).unwrap().root, task.root);

        // What a build left there is no checkout: git would answer for the one around it.
        fs::create_dir_all(old.join("target")).unwrap();
        assert_eq!(hint(&task, &new).unwrap(), told);
        assert_eq!(here(&task, &new, "").err().unwrap().message, said);
        let moved = here(&task, &new, "nothing was left there").unwrap().task;
        assert_eq!(Path::new(&moved.root), new);
        assert_eq!(moved.moves[0].was.root, task.root);
        assert_eq!(moved.moves[0].was.baselines, task.baselines);
        assert_eq!(moved.moves[0].was.files, None);
        assert!(
            moved.baselines[0].begun,
            "nobody can say it did nothing there"
        );
        assert_eq!(hint(&moved, &new), None);
    }

    /// What the checkout at `cwd` lacks of the work of `task`, without the ids of the commits.
    fn lacks(lab: &Lab, task: &Task, cwd: &str) -> Vec<String> {
        let plain = |line: String| match line.strip_prefix("commit ") {
            Some(commit) => commit.split_once(' ').unwrap().1.to_string(),
            None => line,
        };
        let lacks = lacking(task, &lab.at.join(cwd));
        lacks.into_iter().map(plain).collect()
    }

    #[test]
    fn a_checkout_has_the_work_however_it_came_in() {
        let lab = Lab::new();
        let old = lab.worktree("old", "old");
        let task = lab.task(&old);
        lab.git("", "clone -q remote.git other");
        lab.commit("other", "theirs");
        lab.git("other", "push -q");
        lab.git("old", "fetch -q");
        lab.git("old", "merge -q --no-ff -m current origin/main");
        lab.commit("old", "one");
        lab.commit("old", "two");
        lab.git("main", "worktree remove ../old");
        // What others landed came in on its branch, and is not its own.
        assert_eq!(lacks(&lab, &task, "main"), ["two", "one", "current"]);

        // Merged elsewhere, it is not here before this checkout has taken that in.
        lab.git("main", "push -q origin old");
        lab.git("other", "fetch -q");
        lab.git("other", "merge -q --no-ff -m merged origin/old");
        lab.git("other", "push -q origin main");
        lab.git("main", "fetch -q");
        assert!(lacks(&lab, &task, "main").contains(&"two".to_string()));
        lab.worktree("merged", "merged");
        assert!(lacks(&lab, &task, "merged").is_empty());

        // Squashed, the change is there and the commits are not. Others go on.
        lab.git("main", "merge -q --squash old");
        lab.git("main", "commit -q -m squashed");
        lab.commit("main", "later");
        assert!(lacks(&lab, &task, "main").is_empty());
        // Changed again since, nothing tells it from work that never came in.
        fs::write(lab.at.join("main/one"), "another").unwrap();
        lab.git("main", "commit -q -a -m again");
        assert!(lacks(&lab, &task, "main").contains(&"two".to_string()));
    }

    #[test]
    fn a_task_that_follows_takes_along_what_it_is_held_to() {
        let lab = Lab::new();
        let main = lab.at.join("main");
        fs::create_dir_all(main.join(".git/info")).unwrap();
        fs::write(main.join(".git/info/exclude"), "api\n").unwrap();
        let old = lab.worktree("old", "old");
        lab.git("old", "clone -q ../remote.git api");
        let mut task = lab.task(&old);
        let first = task.clone();
        assert_eq!(first.baselines.len(), 2);
        assert!(!follow(&mut task, &main).unwrap(), "its folder is there");
        lab.git("main", "worktree remove --force ../old");

        // A repository below the root it was checked in too: without it that would go unchecked.
        assert!(!follow(&mut task, &main).unwrap());
        assert_eq!(task, first);
        let named = "api, a repository it was checked in too";
        assert_eq!(lacks(&lab, &task, "main"), [named]);
        lab.git("main", "clone -q ../remote.git api");
        assert!(follow(&mut task, &main).unwrap());
        assert_eq!(Path::new(&task.root), main);
        for (was, now) in first.baselines.iter().zip(&task.baselines) {
            assert_eq!((&was.head, &was.tree), (&now.head, &now.tree));
            assert_eq!(was.rest["git_delivery"], now.rest["git_delivery"]);
            // That one is of the files in the old folder.
            assert!(was.rest.contains_key("git_snapshot"));
            assert!(!now.rest.contains_key("git_snapshot"));
            assert!(now.begun, "nobody can say it did nothing there");
        }
        assert_eq!(task.moves[0].was.baselines, first.baselines);
        assert_eq!(task.moves[0].left.len(), 1, "its branch is there");
        assert_eq!(tasks::load(&task.id).unwrap().moves, task.moves);
    }

    #[test]
    fn a_branch_that_is_gone_with_its_folder_is_on_the_record() {
        let lab = Lab::new();
        let mut task = lab.task(&lab.worktree("old", "old"));
        lab.commit("old", "one");
        lab.git("main", "worktree remove ../old");
        lab.git("main", "branch -q -D old");
        assert!(follow(&mut task, &lab.at.join("main")).unwrap());
        let said = task.moves[0].followed();
        for part in [
            "old is gone, with anything",
            "what was committed on old, which is gone too",
        ] {
            assert!(said.contains(part), "{part:?}: {said}");
        }
        assert!(task.moves[0].line().contains("on old, which is gone too"));
    }

    #[test]
    fn what_was_committed_on_no_branch_is_on_the_record_too() {
        let lab = Lab::new();
        let main = lab.at.join("main");
        // A clone knows the remote's default branch as `origin/HEAD`. What others land there is not the task's.
        lab.git("main", "remote set-head origin main");
        lab.git("", "clone -q remote.git other");
        lab.commit("other", "theirs");
        lab.git("other", "push -q");
        lab.git("main", "fetch -q");
        for (name, kept) in [("loose", false), ("kept", true)] {
            lab.git("main", &format!("worktree add -q --detach ../{name} HEAD"));
            let mut task = lab.task(&lab.at.join(name));
            let commit = lab.commit(name, name);
            if kept {
                // Somebody gave the commit a branch, and harness ran something of the task on it.
                lab.git("main", &format!("branch saved {commit}"));
                let run = json!({"id": "E-1", "task": task.id, "head": commit[..12]});
                let book = paths::evidence_dir(&Project::new(&main).id()).join("index.jsonl");
                fs::create_dir_all(book.parent().unwrap()).unwrap();
                fs::write(&book, format!("{run}\n")).unwrap();
            }
            lab.git("main", &format!("worktree remove ../{name}"));
            assert_eq!(follow(&mut task, &main).unwrap(), !kept, "{name}");
            match kept {
                true => assert_eq!(lacks(&lab, &task, "main"), ["kept"]),
                false => {
                    let said = task.moves[0].followed();
                    assert!(
                        said.contains("there, on no branch, cannot be told"),
                        "{said}"
                    );
                }
            }
        }
    }

    #[test]
    fn only_a_folder_that_went_is_gone_and_the_way_on_fits_it() {
        let lab = Lab::new();
        let main = lab.at.join("main");
        let (plain, app) = (lab.at.join("plain"), lab.at.join("main/app"));
        for dir in [&plain, &app] {
            fs::create_dir(dir).unwrap();
        }
        let old = lab.worktree("old", "old");
        let [outside, below, top] = [&plain, &app, &old].map(|root| lab.task(root));
        for task in [&outside, &below, &top] {
            assert_eq!(gone(task, &main), None, "{}", task.root);
        }
        for dir in [&plain, &app] {
            fs::remove_dir(dir).unwrap();
        }
        // Neither was the top of a repository, so its record does not name one.
        for task in [&outside, &below] {
            let said = gone(task, &main).unwrap();
            assert!(
                said.contains("is gone") && said.ends_with("with `git worktree add`)"),
                "{said}"
            );
        }

        lab.git("main", "worktree remove ../old");
        let way = format!("`harness task focus {}`", top.id);
        let said = gone(&top, &main).unwrap();
        assert!(
            said.contains("moves to this checkout") && said.ends_with(&way),
            "{said}"
        );
        // A lane has its own way back.
        let book = json!({&top.id: {"task": top.id}});
        util::write_json(&paths::home().join("lanes.json"), &book, util::DEFAULT_MODE).unwrap();
        let said = gone(&top, &main).unwrap();
        assert!(
            said.ends_with(&format!("`harness lane drop {}`", top.id)),
            "{said}"
        );
        assert!(!follow(&mut top.clone(), &main).unwrap());
        // So people got by until now.
        std::os::unix::fs::symlink(&main, &old).unwrap();
        assert_eq!(gone(&top, &main), None);
    }

    #[test]
    fn of_many_tasks_in_other_checkouts_a_few_are_shown_the_last_touched_first() {
        let lab = Lab::new();
        let feat = lab.worktree("feat", "feat");
        let main = lab.at.join("main");
        for _ in 0..SHOWN + 2 {
            let mut task = lab.task(&main);
            tasks::set_state(&mut task, "active", "", None).unwrap();
        }
        let near = nearby(&feat);
        assert_eq!(near.len(), SHOWN + 2);
        assert!(near.is_sorted_by(|one, next| one.updated >= next.updated));
        let shown = listed(&near);
        assert_eq!(shown.lines().count(), SHOWN + 1, "{shown}");
        assert!(shown.ends_with("(+2 more: `harness task list`)"), "{shown}");
    }

    #[test]
    fn a_root_below_the_top_moves_to_the_same_directory_there() {
        let lab = Lab::new();
        let bare = lab.worktree("bare", "bare");
        let app = lab.at.join("main/app");
        fs::create_dir(&app).unwrap();
        lab.commit("main", "app/x");
        lab.git("main", "push -q");
        let task = lab.task(&app);
        let feat = lab.worktree("feat", "feat");
        lab.commit("feat", "app/y");

        let said = here(&task, &bare, "").err().unwrap().message;
        assert!(said.contains("no such directory"), "{said}");
        // Git names files from the top.
        fs::write(app.join("draft"), "half").unwrap();
        fs::write(app.join("both"), "one").unwrap();
        fs::write(feat.join("app/both"), "one").unwrap();
        let said = here(&task, &feat, "").err().unwrap().message;
        assert!(
            said.contains("  app/draft (not committed)\nBring"),
            "{said}"
        );
        let moved = here(&task, &feat, "somebody's draft").unwrap().task;
        assert_eq!(Path::new(&moved.root), feat.join("app"));
        assert_eq!(moved.base, lab.git("main", "rev-parse HEAD"));
        let last = &moved.moves[0];
        assert_eq!((last.files, last.was.files), (Some(2), Some(2)));
        assert_eq!(last.left, ["app/draft (not committed)"]);
    }

    #[test]
    fn a_task_from_before_the_first_commit_goes_and_comes_back_as_it_was() {
        let lab = Lab::new();
        lab.git("", "init -q --bare -b main empty.git");
        lab.git("", "init -q -b main fresh");
        lab.git("fresh", "remote add origin ../empty.git");
        let fresh = lab.at.join("fresh");
        let task = lab.task(&fresh);
        assert_eq!(task.base, "");
        lab.commit("fresh", "a");
        lab.git("fresh", "push -q -u origin main");
        lab.git(
            "fresh",
            "worktree add -q --no-track -b feat ../feat origin/main",
        );
        let feat = lab.at.join("feat");
        let there = here(&task, &feat, "pushed").unwrap().task;
        assert_eq!(there.moves[0].left.len(), 1, "{:?}", there.moves[0].left);
        lab.commit("feat", "b");
        let back = here(&there, &fresh, "an experiment").unwrap().task;
        assert_eq!((&back.root, &back.base), (&task.root, &task.base));
        assert_eq!(back.baselines[0].head, task.baselines[0].head);
        assert!(back.baselines[0].begun);
    }

    #[test]
    fn the_record_names_commits_before_any_number_of_files() {
        let lab = Lab::new();
        let main = lab.at.join("main");
        let task = lab.task(&main);
        let feat = lab.worktree("feat", "feat");
        lab.commit("main", "own");
        for number in 0..NAMED + 5 {
            fs::write(main.join(format!("draft-{number:02}")), "half").unwrap();
        }
        let said = here(&task, &feat, "").err().unwrap().message;
        let first = said.lines().nth(1).unwrap();
        assert!(
            first.starts_with("  commit ") && first.ends_with(" own"),
            "{said}"
        );
        assert!(said.contains("  (+35 more files)\n"), "{said}");
        let moved = here(&task, &feat, "drafts").unwrap().task;
        let last = &moved.moves[0];
        assert!(last.left[0].ends_with(" own"), "{:?}", last.left);
        assert_eq!((last.left.len(), last.left_more), (NAMED + 1, 5));
        assert!(
            last.line().contains(" own, draft-00 (not committed)"),
            "{}",
            last.line()
        );
        assert!(last.line().contains("(+41 more)"), "{}", last.line());
    }

    #[test]
    fn a_codex_thread_keeps_its_claim_across_worktrees() {
        let mut lab = Lab::new();
        let thread = "12345678-1234-7123-8123-123456789abc";
        lab.home.set_more("CODEX_THREAD_ID", thread);
        let main = lab.at.join("main");
        let mut task = lab.task(&main);
        tasks::set_state(&mut task, "active", "", None).unwrap();
        let feat = lab.worktree("feat", "feat");
        let moved = here(&task, &feat, "").unwrap().task;
        assert_eq!(moved.session, thread);
        assert_eq!(moved.moves[0].session, thread);
        assert_eq!(taken_from(&main, thread).unwrap().id, task.id);
    }

    #[test]
    fn a_session_that_only_its_hook_knows_is_held_by_the_task_it_moved() {
        let lab = Lab::new();
        // As the hook that starts a session writes it down: the process this one runs below.
        let above = unsafe { libc::getppid() } as u32;
        let (_, started, _) = crate::lineage::describe(above).unwrap();
        let agent = json!({"pid": above, "started": started, "agent": "codex", "session": "s-1"});
        let state = paths::auth_state();
        fs::create_dir_all(state.parent().unwrap()).unwrap();
        util::write_json(&state, &json!({"agents": [agent]}), util::PRIVATE_MODE).unwrap();
        let main = lab.at.join("main");
        let mut task = lab.task(&main);
        tasks::set_state(&mut task, "active", "", None).unwrap();
        let feat = lab.worktree("feat", "feat");
        let moved = here(&task, &feat, "").unwrap().task;
        assert_eq!(
            (moved.moves[0].session.as_str(), moved.session.as_str()),
            ("s-1", "")
        );
        assert_eq!(taken_from(&main, "s-1").unwrap().id, task.id);
        assert!(taken_from(&main, "s-2").is_none(), "it is not anybody's");
        assert!(taken_from(&feat, "s-1").is_none(), "it is in hand there");
    }

    #[test]
    fn two_moves_at_once_are_both_on_the_record() {
        let lab = Lab::new();
        let task = lab.task(&lab.at.join("main"));
        let to = [lab.worktree("one", "one"), lab.worktree("two", "two")];
        std::thread::scope(|scope| {
            for to in &to {
                scope.spawn(|| here(&task, to, "").unwrap());
            }
        });
        let moves = tasks::load(&task.id).unwrap().moves;
        assert_eq!(moves.len(), 2);
        assert_eq!(moves[0].was.root, task.root);
        assert_eq!(moves[1].was.root, moves[0].root, "one after the other");
    }

    #[test]
    fn a_submodule_starts_from_the_commit_the_repository_around_it_held() {
        let lab = Lab::new();
        let main = lab.at.join("main");
        let near = "-c protocol.file.allow=always submodule --quiet";
        lab.git("", "clone -q remote.git lib");
        let held = lab.commit("lib", "one");
        lab.git("main", &format!("{near} add ../lib lib"));
        lab.git("main", "commit -q -m lib");
        lab.git("main", "push -q");
        let task = lab.task(&main);
        assert_eq!(task.baselines.len(), 2);
        // Others go on in it, and the task does its own work in the worktree's copy.
        lab.commit("main/lib", "theirs");
        let feat = lab.worktree("feat", "feat");
        let empty = lab.worktree("empty", "empty");
        lab.git("feat", &format!("{near} update --init"));
        lab.commit("feat/lib", "own");

        let (now, _) = measured(&task, &feat).unwrap();
        let inner = now.baselines.iter().find(|known| known.path == "lib");
        assert_eq!(inner.unwrap().head, held);
        let theirs = ["commit theirs in lib", "lib (not committed)"].map(String::from);
        let theirs = (theirs.to_vec(), 0);
        assert_eq!(lab.left(&task, &feat), theirs);
        // Where it was never fetched there is nothing to measure it from.
        let (now, _) = measured(&task, &empty).unwrap();
        assert!(now.baselines.iter().all(|known| known.path.is_empty()));
        assert_eq!(lab.left(&task, &empty), theirs);
    }
}
