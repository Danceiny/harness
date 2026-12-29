//! Which project a past session belongs to.
//!
//! Most of the worktrees agents worked in are gone by the time somebody asks. Four rules, the surest first:
//! the directory itself, as the hooks would place it; the origin the tool wrote down; the repository the
//! directory lay in; the worktrees that lay beside it. Where none holds the session stays unplaced, with
//! its directory written down: a wrong project hides a session better than no project does.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::paths::{self, Project};
use crate::projects;
use crate::transcript_archive;
use crate::util;

use super::sources::{together, Found};

/// Where sessions go that belong to no repository: a name no project id can have.
pub const UNPLACED: &str = "_unplaced";

/// What the hooks call the project at `root`, and what its origin (or its directory) alone would.
#[derive(Debug, Clone, Default, PartialEq)]
struct Named {
    id: String,
    derived: String,
}

/// The projects met among one lot of sessions. Asked together, because the answer about one session may
/// lie in another: an origin tells which project only once a repository with that origin was met.
#[derive(Default)]
pub struct Places {
    /// The project's root, by the directory asked about.
    roots: HashMap<PathBuf, Option<PathBuf>>,
    names: HashMap<PathBuf, Named>,
    /// By what an origin alone would call it: the ids repositories with that origin have here, with how
    /// many of the sessions are theirs.
    origins: HashMap<String, BTreeMap<String, usize>>,
    /// The repository of the worktrees beside, by the directory that holds them.
    beside: HashMap<PathBuf, Option<PathBuf>>,
}

/// `directory`, or the nearest one above it that is still there. None for a path that is not one.
fn surviving(directory: &str) -> Option<PathBuf> {
    let path = Path::new(directory);
    if !path.is_absolute() {
        return None;
    }
    path.ancestors()
        .find(|place| place.is_dir())
        .map(Path::to_path_buf)
}

/// A directory everything lands in: what lies beside something there says nothing about it.
fn shared(directory: &Path) -> bool {
    let same = |other: &Path| util::realpath(other) == util::realpath(directory);
    directory.parent().is_none()
        || same(&paths::user_home())
        || same(&std::env::temp_dir())
        || ["/tmp", "/var/tmp"]
            .iter()
            .any(|place| same(Path::new(place)))
}

/// The repository whose worktrees `parent` holds: at least two, none of another, and no other repository beside them.
/// A directory for all of somebody's work says nothing about what else lay in it.
fn repository_of_worktrees(parent: &Path) -> Option<PathBuf> {
    if shared(parent) {
        return None;
    }
    let mut worktrees = 0;
    let mut repositories = BTreeSet::new();
    for entry in fs::read_dir(parent).ok()?.flatten() {
        let git = entry.path().join(".git");
        // A linked worktree has a file where a repository has a directory.
        if git.is_dir() {
            repositories.insert(util::realpath(&entry.path()));
            continue;
        }
        let Ok(link) = fs::read_to_string(git) else {
            continue;
        };
        let Some(gitdir) = link.trim().strip_prefix("gitdir:") else {
            continue;
        };
        let Some((repository, _)) = gitdir.trim().split_once("/.git/worktrees/") else {
            continue;
        };
        repositories.insert(util::realpath(&entry.path().join(repository)));
        worktrees += 1;
    }
    if worktrees < 2 || repositories.len() != 1 {
        return None;
    }
    repositories.pop_first()
}

/// Whether sessions can be filed under the id a project gives itself: the name of one directory, fit to be shown. The
/// file that says it came with the repository, and a clone does not choose where on this disk they go.
fn files_under(id: &str) -> bool {
    transcript_archive::validate_id(id).is_ok()
        && id != UNPLACED
        && id.len() <= 200
        && !id.chars().any(super::unseen)
}

impl Places {
    /// Look at every directory the sessions worked in. None when that takes longer than `until`.
    pub fn survey(found: &[&Found], until: Option<Instant>) -> Option<Self> {
        let late = || super::sources::late(until);
        if late() {
            return None;
        }
        let mut places = Self::default();
        // Where the engineer's projects are, whether or not a session of today worked there.
        let registered = projects::entries()
            .unwrap_or_default()
            .into_iter()
            .flat_map(|entry| entry.roots);
        let registered: Vec<PathBuf> = registered
            .map(|root| paths::expand_user(&root))
            .filter(|root| root.is_dir())
            .collect();
        let mut asked: BTreeSet<PathBuf> = registered.iter().cloned().collect();
        for session in found {
            let Some(here) = surviving(&session.cwd) else {
                continue;
            };
            // A directory that is gone lay in the home directory with everything else.
            if here == Path::new(&session.cwd) || !shared(&here) {
                asked.insert(here);
            }
        }
        places.learn(&asked.into_iter().collect::<Vec<_>>(), &late);
        for root in &registered {
            if let Some(named) = places.named(root).cloned() {
                places
                    .origins
                    .entry(named.derived)
                    .or_default()
                    .entry(named.id)
                    .or_default();
            }
        }
        let mut held: BTreeSet<PathBuf> = BTreeSet::new();
        for session in found {
            let Some(here) = surviving(&session.cwd) else {
                continue;
            };
            match places.named(&here).cloned() {
                Some(named) => {
                    let ids = places.origins.entry(named.derived).or_default();
                    *ids.entry(named.id).or_default() += 1;
                }
                None if here != Path::new(&session.cwd) => {
                    held.insert(here);
                }
                None => {}
            }
        }
        for parent in held {
            let found = repository_of_worktrees(&parent);
            places.beside.insert(parent, found);
        }
        let more: Vec<PathBuf> = places.beside.values().flatten().cloned().collect();
        places.learn(&more, &late);
        (!late()).then_some(places)
    }

    /// Find the project of each directory, as [`paths::project_at`] does for the hooks. Starting git is most
    /// of what that costs, and agents work in hundreds of directories: it is asked once for each repository, and
    /// not when it is `late`.
    fn learn(&mut self, directories: &[PathBuf], late: &(dyn Fn() -> bool + Sync)) {
        let holds_git = |place: &&Path| place.join(".git").symlink_metadata().is_ok();
        let starts: Vec<(PathBuf, Option<PathBuf>)> = directories
            .iter()
            .map(|directory| {
                let start = util::realpath(directory);
                let repository = start.ancestors().find(holds_git).map(Path::to_path_buf);
                (start, repository)
            })
            .collect();
        let repositories: Vec<PathBuf> = starts
            .iter()
            .filter_map(|(_, repository)| repository.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let tops = together(&repositories, |place| {
            let top = if late() {
                None
            } else {
                util::git_toplevel(place)
            };
            top.map(|top| util::realpath(&top))
        });
        let tops: HashMap<&PathBuf, Option<PathBuf>> = repositories.iter().zip(tops).collect();
        let found: Vec<Option<PathBuf>> = starts
            .iter()
            .map(|(start, repository)| {
                let top = repository.as_ref().and_then(|place| tops[place].clone());
                paths::project_within(start.clone(), top).map(|project| project.root)
            })
            .collect();
        let roots: Vec<PathBuf> = found
            .iter()
            .flatten()
            .filter(|root| !self.names.contains_key(*root))
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let names = together(&roots, |root| {
            if late() {
                return Named::default();
            }
            let derived = paths::derive_project_id(root);
            let project = Project::lenient(root);
            let own = project.initialized().then(|| project.id());
            Named {
                id: own.filter(|id| files_under(id)).unwrap_or(derived.clone()),
                derived,
            }
        });
        self.names.extend(roots.into_iter().zip(names));
        self.roots.extend(directories.iter().cloned().zip(found));
    }

    fn named(&self, directory: &Path) -> Option<&Named> {
        self.names.get(self.roots.get(directory)?.as_ref()?)
    }

    /// The id of the project a session belongs to, or [`UNPLACED`].
    pub fn of(&self, session: &Found) -> String {
        let here = surviving(&session.cwd);
        let there = here
            .as_deref()
            .filter(|here| *here == Path::new(&session.cwd));
        if let Some(named) = there.and_then(|directory| self.named(directory)) {
            return named.id.clone();
        }
        if let Some(derived) = paths::id_of_origin(&session.origin) {
            // The project most of the sessions with this origin are in; a repository not on this machine
            // is called what `harness init` would call it.
            return self
                .origins
                .get(&derived)
                .and_then(|ids| ids.iter().max_by_key(|(_, sessions)| **sessions))
                .map_or(derived, |(id, _)| id.clone());
        }
        // Not by what lies there with everything else, should even the home directory be under git.
        let above = here
            .as_deref()
            .filter(|here| there.is_none() && !shared(here));
        let named = above.and_then(|above| {
            let beside = || self.beside.get(above).and_then(Option::as_ref);
            self.named(above).or_else(|| self.named(beside()?))
        });
        named.map_or(UNPLACED.to_string(), |named| named.id.clone())
    }
}

/// The directory behind the name Cursor gives a project: its path, with a dash for everything that is not a
/// letter or a digit. Several paths can share a name; it is told only when a single one on this machine does.
pub fn cursor_directory(transcript: &Path) -> Option<String> {
    let name = transcript
        .ancestors()
        .nth(3)?
        .file_name()?
        .to_string_lossy()
        .into_owned();
    let mut found = Vec::new();
    walk(Path::new("/"), &name, 0, &mut found);
    (found.len() == 1).then(|| found.remove(0).to_string_lossy().into_owned())
}

fn walk(at: &Path, rest: &str, depth: usize, found: &mut Vec<PathBuf>) {
    if depth > 24 || found.len() > 1 {
        return;
    }
    for entry in fs::read_dir(at).into_iter().flatten().flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let dashed: String = entry
            .file_name()
            .to_string_lossy()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let dashed = dashed.trim_start_matches('-');
        if dashed.is_empty() {
            continue;
        }
        if rest == dashed {
            found.push(entry.path());
        } else if let Some(below) = rest
            .strip_prefix(dashed)
            .and_then(|rest| rest.strip_prefix('-'))
        {
            walk(
                &entry.path(),
                below.trim_start_matches('-'),
                depth + 1,
                found,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};

    fn session(cwd: &Path, origin: &str) -> Found {
        Found {
            cwd: cwd.to_string_lossy().into_owned(),
            origin: origin.to_string(),
            ..Found::default()
        }
    }

    fn placed(sessions: &[Found]) -> Vec<String> {
        let all: Vec<&Found> = sessions.iter().collect();
        let places = Places::survey(&all, None).unwrap();
        sessions.iter().map(|session| places.of(session)).collect()
    }

    /// A scratch home directory, with the machine home inside it.
    fn sandbox() -> (Home, PathBuf) {
        let mut home = Home::new("place-");
        let user = util::realpath(home.dir.path()).join("ada");
        fs::create_dir_all(&user).unwrap();
        home.set_more("HOME", user.to_str().unwrap());
        home.set_more("HARNESS_PROJECT", "");
        (home, user)
    }

    #[test]
    fn a_directory_that_is_there_is_placed_as_the_hooks_place_it() {
        let (mut home, user) = sandbox();
        let repo = user.join("work/atlas");
        testutil::repository(&repo);
        fs::create_dir_all(repo.join("docs/deep")).unwrap();
        fs::create_dir_all(user.join("notes")).unwrap();
        let ask = [
            session(&repo.join("docs/deep"), ""),
            session(&user.join("notes"), ""),
        ];
        assert_eq!(placed(&ask), ["atlas", UNPLACED]);
        // The id the project adopted wins over the name of its directory, and over HARNESS_PROJECT.
        fs::create_dir_all(repo.join(".harness")).unwrap();
        fs::write(
            repo.join(".harness/project.toml"),
            "[project]\nid = \"chosen\"\n",
        )
        .unwrap();
        home.set_more("HARNESS_PROJECT", user.join("notes").to_str().unwrap());
        assert_eq!(placed(&ask), ["chosen", UNPLACED]);
        // Not one that leads out of harness's own directory, hides, or writes on the terminal.
        for id in [
            "../../Sites",
            "..",
            UNPLACED,
            "two\\nlines",
            &"x".repeat(300),
        ] {
            let adopted = format!("[project]\nid = \"{id}\"\n");
            fs::write(repo.join(".harness/project.toml"), adopted).unwrap();
            assert_eq!(placed(&ask), ["atlas", UNPLACED], "{id}");
        }
        let all: Vec<&Found> = ask.iter().collect();
        assert!(Places::survey(&all, Some(Instant::now())).is_none(), "late");
    }

    #[test]
    fn an_origin_leads_to_the_repository_on_this_machine_before_it_names_a_new_one() {
        let (_home, user) = sandbox();
        let repo = user.join("work/atlas");
        testutil::repository(&repo);
        testutil::git(
            &repo,
            &[
                "git",
                "remote",
                "add",
                "origin",
                "git@example.com:Ada/Atlas.git",
            ],
        );
        fs::create_dir_all(repo.join(".harness")).unwrap();
        fs::write(
            repo.join(".harness/project.toml"),
            "[project]\nid = \"chosen\"\n",
        )
        .unwrap();
        let gone = user.join("elsewhere/gone");
        let ask = [
            session(&gone, "https://example.com/ada/atlas"),
            session(&gone, "https://example.com/ada/unknown.git"),
            session(&gone, ""),
        ];
        assert_eq!(
            placed(&ask),
            ["ada-atlas", "ada-unknown", UNPLACED],
            "nothing else met: the origin's own name"
        );
        let mut with_the_repository = ask.to_vec();
        with_the_repository.push(session(&repo, ""));
        assert_eq!(
            placed(&with_the_repository),
            ["chosen", "ada-unknown", UNPLACED, "chosen"]
        );
    }

    #[test]
    fn a_directory_that_is_gone_is_placed_by_the_repository_it_lay_in() {
        let (_home, user) = sandbox();
        let repo = user.join("work/atlas");
        testutil::repository(&repo);
        let ask = [
            session(&repo.join(".claude/worktrees/gone"), ""),
            session(&user.join("gone"), ""),
            session(Path::new("relative/gone"), ""),
            session(Path::new(""), ""),
        ];
        assert_eq!(placed(&ask), ["atlas", UNPLACED, UNPLACED, UNPLACED]);
        // A home directory under git (dotfiles) does not take in what lay beside it.
        testutil::repository(&user);
        assert_eq!(placed(&ask)[1], UNPLACED);
        // Not even when somebody worked in the home directory itself.
        let at_home = session(&user, "");
        let all = [ask.as_slice(), &[at_home]].concat();
        assert_eq!(placed(&all)[1..2], [UNPLACED]);
        assert_ne!(placed(&all)[4], UNPLACED);
    }

    #[test]
    fn a_worktree_that_is_gone_is_placed_by_two_that_lay_beside_it() {
        let (mut home, user) = sandbox();
        let repo = user.join("work/atlas");
        testutil::repository(&repo);
        let trees = user.join("trees");
        let add = |name: &str| {
            let path = trees.join(name);
            testutil::git(
                &repo,
                &[
                    "git",
                    "worktree",
                    "add",
                    "-q",
                    "--detach",
                    path.to_str().unwrap(),
                ],
            );
            assert!(path.join(".git").is_file());
        };
        let ask = [
            session(&trees.join("gone"), ""),
            session(&trees.join("one"), ""),
        ];
        add("one");
        assert_eq!(
            placed(&ask),
            [UNPLACED, "one"],
            "one beside it proves nothing"
        );
        add("two");
        // Without an origin the hooks call a worktree by its directory. The one that is gone is called by
        // its repository, never by a neighbour.
        assert_eq!(placed(&ask), ["atlas", "one"]);
        // Another repository's worktree beside them: no longer one answer.
        let other = user.join("work/other");
        testutil::repository(&other);
        let path = trees.join("three");
        testutil::git(
            &other,
            &[
                "git",
                "worktree",
                "add",
                "-q",
                "--detach",
                path.to_str().unwrap(),
            ],
        );
        assert_eq!(placed(&ask)[0], UNPLACED);
        fs::remove_dir_all(&path).unwrap();
        assert_eq!(placed(&ask)[0], "atlas");
        // Nor where another repository lies beside them: what is gone may have been one as well.
        testutil::repository(&trees.join("third"));
        assert_eq!(placed(&ask)[0], UNPLACED);
        fs::remove_dir_all(trees.join("third")).unwrap();
        // Everything lands in the directory for temporary files.
        home.set_more("TMPDIR", trees.to_str().unwrap());
        assert_eq!(placed(&ask)[0], UNPLACED);
    }

    #[test]
    fn a_name_cursor_gave_is_read_back_only_when_one_directory_answers_to_it() {
        let (_home, user) = sandbox();
        fs::create_dir_all(user.join("my.work/a-b")).unwrap();
        let dashed: String = user
            .join("my.work/a-b")
            .to_string_lossy()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let name = dashed.trim_start_matches('-');
        let transcript = user
            .join(".cursor/projects")
            .join(name)
            .join("agent-transcripts/S/S.jsonl");
        assert_eq!(
            cursor_directory(&transcript),
            Some(user.join("my.work/a-b").to_string_lossy().into_owned())
        );
        fs::create_dir_all(user.join("my.work/a/b")).unwrap();
        assert_eq!(cursor_directory(&transcript), None, "two answer to it");
    }
}
