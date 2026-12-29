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
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::bail;
use crate::paths::{self, Project};
use crate::tasks::{self, Baseline, Task};
use crate::util::{self, Result};
use crate::{journal, lanes};

/// How much of what stays behind the record names. An old checkout can hold thousands of files.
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
    /// Everything else that counted there and does not here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<String>,
    /// How many more there are than `left` names.
    #[serde(skip_serializing_if = "is_zero")]
    pub left_more: usize,
    /// The items that stood open there when the task was last checked.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<String>,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// A commit as the lines about a move show it.
pub fn short(commit: &str) -> &str {
    &commit[..commit.len().min(12)]
}

fn branch(name: &str) -> &str {
    match name {
        "" | "HEAD" => "no branch",
        name => name,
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
            let more = self.left.len().saturating_sub(SHOWN) + self.left_more;
            let mut left = self.left[..self.left.len().min(SHOWN)].join(", ");
            if more > 0 {
                left += &format!(" (+{more} more)");
            }
            parts.push(format!("left behind: {left}"));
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
    let (now, trunk) = measured(&task, &root)?;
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
    let behind = behind(&task, &root, &now);
    let why = util::one_line(why, 300);
    if !behind.left.is_empty() && why.is_empty() {
        bail!("{}", ask(&task, &behind));
    }

    let from = PathBuf::from(&task.root);
    was.files = count(&from, &task);
    let mut entry = Move {
        at: util::iso(util::now()),
        by: tasks::me().unwrap_or_default(),
        why,
        root: now.root.clone(),
        branch: now.branch.clone(),
        base: now.base.clone(),
        trunk,
        others: behind.others,
        left_more: behind.left.len().saturating_sub(NAMED),
        left: behind.left.into_iter().take(NAMED).collect(),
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
    let session = tasks::current_session();
    if held && !session.is_empty() {
        task.session = session;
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

fn measure_of(task: &Task) -> Measure {
    let root = Path::new(&task.root);
    Measure {
        root: task.root.clone(),
        checkout: if root.is_dir() {
            paths::checkout(root)
        } else {
            String::new()
        },
        branch: task.branch.clone(),
        base: task.base.clone(),
        head: util::git_head(root),
        baselines: task.baselines.clone(),
        ..Measure::default()
    }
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
    if !root.is_dir() {
        return None;
    }
    tasks::changed_files(root, task)
        .ok()
        .flatten()
        .map(|files| files.len())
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
    let within = util::git_toplevel(from).and_then(|old| {
        let within = util::realpath(from);
        let within = within.strip_prefix(util::realpath(&old));
        within.map(Path::to_path_buf).ok()
    });
    let within = within.unwrap_or_default();
    if place.is_empty() {
        bail!(
            "{} works in {}, which is no git checkout: there is no other checkout of it to move to",
            task.named(),
            task.root
        );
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
    let root = Path::new(&task.root);
    if util::git_toplevel(root).is_some() {
        return paths::place(root);
    }
    let known = task.baselines.iter().find(|known| known.path.is_empty());
    known.map(|known| known.place.clone()).unwrap_or_default()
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
    let name = trunk
        .trim_start_matches("refs/remotes/")
        .trim_start_matches("refs/heads/")
        .to_string();
    let (_, own, _) = util::git_ask(repo, &["symbolic-ref", "--quiet", "HEAD"]);
    if !own.is_empty() && same_name(&own, &trunk) {
        let commit = common(repo, began, &head);
        if commit.is_empty() {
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
            match held.or_else(|| start(&repo, &began(&path)).ok().map(|start| start.commit)) {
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

// --- what stays behind -------------------------------------------------------------------------------------

/// What counted as the task's change where it was, or was done where it goes, and does not count there.
#[derive(Default)]
struct Behind {
    /// What may be this task's own: files nobody committed, commits made in either checkout, and commits on
    /// no default branch.
    left: Vec<String>,
    /// Commits that came in from elsewhere and are on the default branch: other people's.
    others: usize,
}

fn behind(task: &Task, root: &Path, now: &Measure) -> Behind {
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
    // The new checkout may itself lie in a directory of the old one.
    let is_here = |path: &str| !path.is_empty() && util::realpath(&from.join(path)) == root;
    let start = |path: &str| {
        let new = now.baselines.iter().find(|new| new.path == path);
        let base = path.is_empty().then_some(&now.base);
        base.or(new.map(|new| &new.head)).map(String::as_str)
    };
    for old in known.iter().filter(|old| !is_here(&old.path)) {
        let (repo, here) = (below(from, &old.path), below(root, &old.path));
        if util::git_toplevel(&repo).is_none() {
            let gone = repo.display();
            out.left.push(format!(
                "{gone} is gone, with anything that was not committed there"
            ));
        } else if util::realpath(&repo) != util::realpath(&here) {
            out.left.extend(files_left(&repo, &here, &old.path));
        }
        commits_left(&mut out, task, old, &repo, &here, start(&old.path));
    }
    for path in tasks::repo_paths(from) {
        // With no start on record, all of it counted.
        let told = known.iter().any(|known| known.path == path) || start(&path).is_some();
        if !told && !is_here(&path) {
            out.left.push(format!(
                "{path}, a repository that was not there when the task began"
            ));
        }
    }
    out
}

/// The files nobody committed in `repo` that `here`, its place in the new checkout, does not hold just so.
fn files_left(repo: &Path, here: &Path, path: &str) -> Vec<String> {
    let Some(files) = tasks::uncommitted(repo) else {
        return vec![format!(
            "what is not committed in {}, which git cannot tell",
            repo.display()
        )];
    };
    let place = paths::place(repo);
    let another = |inside: PathBuf| inside.join(".git").exists() && paths::place(&inside) == place;
    files
        .into_iter()
        // Another checkout of the repository, in a directory of this one, is nobody's change.
        .filter(|file| !another(repo.join(file)))
        .filter(|file| !same(&repo.join(file), &here.join(file)))
        .map(|file| format!("{} (not committed)", within(path, &file)))
        .collect()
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

fn within(path: &str, file: &str) -> String {
    if path.is_empty() {
        file.to_string()
    } else {
        format!("{path}/{file}")
    }
}

/// The commits since `old` that do not count from `start` in `here`, the place of `repo` in the new checkout.
fn commits_left(
    out: &mut Behind,
    task: &Task,
    old: &Baseline,
    repo: &Path,
    here: &Path,
    start: Option<&str>,
) {
    if old.head.is_empty() {
        return;
    }
    // A checkout that is gone leaves the branch the task was on.
    let (at, tip) = if util::git_toplevel(repo).is_some() {
        (repo, util::git_head(repo))
    } else {
        let branch = branch_ref(here, &format!("refs/heads/{}", old.branch));
        (here, branch.unwrap_or_default())
    };
    let since = format!("^{}", old.head);
    let work = |at: &Path, tip: &str, but: &[&str]| match tip {
        "" => Some(Vec::new()),
        tip => commits(at, &[&["--no-merges", tip], but].concat()),
    };
    let Some(counted) = work(at, &tip, &[&since]) else {
        let (at, since) = (at.display(), short(&old.head));
        out.left.push(format!(
            "what was committed in {at} since {since}, which git cannot tell"
        ));
        return;
    };
    let still = start.and_then(|start| work(here, "HEAD", &[&format!("^{start}")]));
    let still: BTreeSet<String> = still.into_iter().flatten().collect();
    // What came to be here meanwhile, seen in the old checkout or not.
    let came = work(here, "HEAD", &[&since]).unwrap_or_default();
    // What nobody else has: it is on no default branch.
    let shared = trunk(at).map(|trunk| format!("^{trunk}"));
    let open = |at: &Path, tip: &str| work(at, tip, &[&since, shared.as_ref()?]);

    let own = open(at, &tip).unwrap_or_else(|| counted.clone());
    let mut own: BTreeSet<String> = own.into_iter().collect();
    let mut seen = vec![(at, counted.clone()), (here, came.clone())];
    let began = util::parse_iso(&task.created).map_or(0, |at| at.timestamp());
    for (repo, all) in [(at, &counted), (here, &came)] {
        // What was made in one of the two since the task began, merged or not. Without a log to tell, all of it.
        let Some(made) = made_in(repo, began) else {
            own.extend(all.iter().cloned());
            continue;
        };
        // It may be on a branch that was left since. Squashed, the default branch has the change and not the
        // commit, and nothing else says whose that was. What an amend or a rebase replaced is on no branch.
        let aside = open(repo, "--branches").into_iter().flatten();
        let aside = aside.filter(|commit| made.contains(commit));
        seen.push((repo, aside.collect()));
        own.extend(made);
    }

    let gone = |commit: &&String| !still.contains(*commit);
    let others = counted.iter().filter(gone);
    out.others += others.filter(|commit| !own.contains(*commit)).count();
    let mut named: BTreeSet<&String> = BTreeSet::new();
    for (repo, commits) in &seen {
        let mine = commits.iter().filter(gone);
        let mine = mine.filter(|commit| own.contains(*commit) && named.insert(*commit));
        let lines = subjects(repo, &mine.collect::<Vec<_>>());
        out.left
            .extend(lines.into_iter().map(|line| match old.path.as_str() {
                "" => format!("commit {line}"),
                path => format!("commit {line} in {path}"),
            }));
    }
}

/// The commits that came to be in this very checkout since `began`, as its own log of HEAD tells them from those
/// a pull, a merge or a checkout brought. None when there is no such log.
fn made_in(repo: &Path, began: i64) -> Option<BTreeSet<String>> {
    // Asked to show a log that is not there, git shows the branch's: every checkout writes to that one.
    if util::git_ask(repo, &["reflog", "exists", "HEAD"]).0 != 0 {
        return None;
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
    let (code, out, _) = util::git_ask(repo, &words);
    let made = |how: &str| {
        let what = how.split_once(':').map_or(how, |(what, _)| what);
        let makes = ["commit", "cherry-pick", "revert", "am"];
        // A rebase, a pull's too, makes the commits it carries over anew.
        let remakes = [
            "(pick)",
            "(reword)",
            "(edit)",
            "(squash)",
            "(fixup)",
            "(continue)",
        ];
        makes.iter().any(|word| what.starts_with(word))
            || remakes.iter().any(|step| what.ends_with(step))
    };
    (code == 0 && !out.is_empty()).then(|| {
        let lines = out.lines().filter_map(|line| {
            let mut words = line.splitn(3, ' ');
            Some((words.next()?, words.next()?, words.next()?))
        });
        // `HEAD@{<seconds>}`
        let when = |entry: &str| {
            let inside = entry.split_once('{').map_or("", |(_, inside)| inside);
            inside.trim_end_matches('}').parse().unwrap_or(i64::MAX)
        };
        let made = lines.filter(|(_, entry, how)| made(how) && when(entry) >= began);
        made.map(|(commit, _, _)| commit.to_string()).collect()
    })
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

/// What to say when something stays behind and nobody said whose it is.
fn ask(task: &Task, behind: &Behind) -> String {
    let shown = behind.left.iter().take(12);
    let mut lines: Vec<String> = shown.map(|line| format!("  {line}")).collect();
    if behind.left.len() > lines.len() {
        lines.push(format!("  (+{} more)", behind.left.len() - lines.len()));
    }
    format!(
        "not moved: this may be the work of {}, and would not be checked here:\n{}\nBring over what still has \
         to be checked: commit it, then merge or cherry-pick it here. For the rest say why it need not be, \
         for the record: `harness task move {} --here --why \"<whose it is, or where it was merged>\"`",
        task.named(),
        lines.join("\n"),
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
    let root = Path::new(&task.root);
    task.workspace.is_empty()
        && place_of(task) == paths::place(cwd)
        && (!root.is_dir() || paths::checkout(root) != paths::checkout(cwd))
        && lanes::of(&task.id).is_ok_and(|lane| lane.is_none())
}

/// What to tell somebody in `cwd` whose task is checked in another checkout of the repository.
pub fn hint(task: &Task, cwd: &Path) -> Option<String> {
    let open = tasks::OPEN_STATES.contains(&task.state.as_str());
    (open && is_elsewhere(task, cwd)).then(|| {
        let stands = Path::new(&task.root).is_dir();
        format!(
            "It is checked in {} ({}), {}. Is the work here? `harness task move {} --here`",
            task.root,
            branch(&task.branch),
            if stands {
                "not in this checkout"
            } else {
                "which is gone"
            },
            task.id
        )
    })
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
    held.find(|task| task.session == session && !tasks::in_checkout(task, root))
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
    use super::*;
    use crate::testutil::Home;

    /// An engineer, a repository with a remote, and its main checkout, `main`.
    struct Lab {
        at: PathBuf,
        _home: Home,
    }

    impl Lab {
        fn new() -> Self {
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
                _home: home,
            };
            lab.git("", "init -q --bare -b main remote.git");
            lab.git("", "init -q -b main main");
            lab.git("main", "remote add origin ../remote.git");
            lab.commit("main", "a");
            lab.git("main", "push -q -u origin main");
            lab
        }

        /// What git says in `cwd`. The words of the command are parted by blanks.
        fn git(&self, cwd: &str, command: &str) -> String {
            let words: Vec<&str> = command.split(' ').collect();
            let (code, out, error) = util::git(&self.at.join(cwd), &words);
            assert_eq!(code, 0, "git {command} in {cwd}: {error}");
            out
        }

        /// One more commit in `cwd`, named after the file it writes.
        fn commit(&self, cwd: &str, file: &str) -> String {
            fs::write(self.at.join(cwd).join(file), file).unwrap();
            self.git(cwd, &format!("add {file}"));
            self.git(cwd, &format!("commit -q -m {file}"));
            self.git(cwd, "rev-parse HEAD")
        }

        /// A linked worktree on a branch of its own, cut from the default branch.
        fn worktree(&self, at: &str, branch: &str) -> PathBuf {
            let path = self.at.join(at);
            let add = "worktree add -q --no-track -b";
            self.git(
                "main",
                &format!("{add} {branch} {} origin/main", path.display()),
            );
            path
        }

        fn task(&self, root: &Path) -> Task {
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

        /// What stays behind when `task` moves to `to`: by name, without the ids of the commits, and by count.
        fn left(&self, task: &Task, to: &Path) -> (Vec<String>, usize) {
            let (now, _) = measured(task, to).unwrap();
            let behind = behind(task, to, &now);
            let plain = |line: String| match line.strip_prefix("commit ") {
                Some(commit) => format!("commit {}", commit.split_once(' ').unwrap().1),
                None => line,
            };
            let mut left: Vec<String> = behind.left.into_iter().map(plain).collect();
            left.sort();
            (left, behind.others)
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
        assert!(start(&main, "").is_err(), "not known, and not guessed");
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
        // Made before the task began, they are no more its own than what others landed.
        let later = Task {
            created: util::iso(util::now() + chrono::TimeDelta::hours(1)),
            ..task.clone()
        };
        assert_eq!(lab.left(&later, &feat), (Vec::new(), 3));

        // Files nobody committed: not what the new checkout holds just so, nor another checkout.
        fs::write(main.join("draft"), "one").unwrap();
        fs::write(main.join("both"), "one").unwrap();
        fs::write(feat.join("both"), "one").unwrap();
        fs::write(main.join("theirs"), "changed").unwrap();
        fs::remove_file(main.join("a")).unwrap();
        lab.worktree("main/inside", "inside");
        lab.git("main", "clone -q ../remote.git stranger");
        let (left, others) = lab.left(&task, &feat);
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
        assert_eq!((left, others), (lines(&named), 1));

        // With no log to tell who made what, what others landed is named as well.
        for log in ["logs/HEAD", "worktrees/feat/logs/HEAD"] {
            fs::remove_file(main.join(".git").join(log)).unwrap();
        }
        let (left, others) = lab.left(&task, &feat);
        assert!(left.contains(&"commit theirs".to_string()), "{left:?}");
        assert_eq!(others, 0);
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
        // What was there before the task began was never its own.
        let later = Task {
            created: util::iso(util::now() + chrono::TimeDelta::hours(1)),
            ..there.clone()
        };
        assert_eq!(lab.left(&later, &feat), (Vec::new(), 1));
        // Nor does it help to call another branch the default one: what was made here is still named.
        lab.git("feat", "switch -q feat");
        lab.git("feat", "push -q origin feat:decoy");
        fs::create_dir_all(feat.join(".harness")).unwrap();
        let settings = "[project]\nid = \"demo\"\nbase = \"decoy\"\n";
        fs::write(feat.join(".harness/project.toml"), settings).unwrap();
        assert_eq!(lab.left(&here, &feat), (lines(&["commit own"]), 0));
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
        assert!(told.contains("which is gone. Is the work here?"), "{told}");
        let said = here(&task, &new, "").err().unwrap().message;
        for part in ["old is gone", " b\n", "--why"] {
            assert!(said.contains(part), "{part:?}: {said}");
        }
        assert_eq!(tasks::load(&task.id).unwrap().root, task.root);

        let moved = here(&task, &new, "nothing was left there").unwrap().task;
        assert_eq!(Path::new(&moved.root), new);
        assert_eq!(moved.moves[0].was.root, task.root);
        assert_eq!(moved.moves[0].was.baselines, task.baselines);
        assert!(
            moved.baselines[0].begun,
            "nobody can say it did nothing there"
        );
        assert_eq!(hint(&moved, &new), None);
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
        let moved = here(&task, &feat, "").unwrap().task;
        assert_eq!(Path::new(&moved.root), feat.join("app"));
        assert_eq!(moved.base, lab.git("main", "rev-parse HEAD"));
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
        let named = |lines_: &[&str]| (lines(lines_), 0);
        let theirs = ["commit theirs in lib", "lib (not committed)"];
        assert_eq!(lab.left(&task, &feat), named(&theirs));
        // Where it was never fetched there is nothing to measure it from.
        let (now, _) = measured(&task, &empty).unwrap();
        assert!(now.baselines.iter().all(|known| known.path.is_empty()));
        assert_eq!(lab.left(&task, &empty), named(&theirs));
    }

    fn lines(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }
}
