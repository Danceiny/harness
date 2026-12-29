//! Which git repository a directory is in, read from git's own files.
//!
//! The task in hand, the approvals, the accepted contract and the state of the Definition of Done are kept
//! under names made from this answer ([`crate::paths::place`], [`crate::paths::checkout`]). It used to be
//! asked of a `git` process, and on a machine too busy for git to answer within its minute the directory
//! was taken for one outside any repository. That is another checkout: a lease was booked without its task,
//! and a task could be closed under a contract nobody had accepted.
//!
//! So the files are read, which starts no process. Where somebody's settings decide, git is asked. And when
//! neither can say, that is an error here, never an answer.
//!
//! gitrepository-layout(5) describes the files. `.git` is the repository, or a file that says where it is
//! (`gitdir: <path>`: a linked worktree, a submodule). A linked worktree's own directory names the one it
//! shares with the other checkouts in `commondir`.
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use crate::bail;
use crate::util::{self, HarnessError, Result};

/// A repository, seen from one of its directories. Every path is free of symbolic links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    /// The git directory all its checkouts share: `.git`.
    pub common: PathBuf,
    /// This checkout's own: the same one, or `.git/worktrees/<name>` in a linked worktree.
    pub own: PathBuf,
    /// The top of the checkout; none in a bare repository and inside a git directory.
    pub top: Option<PathBuf>,
}

/// What the files say.
#[derive(Debug, PartialEq, Eq)]
enum Found {
    Outside,
    Inside(Repository),
    /// It takes git: somebody's settings decide.
    AskGit,
}

/// How git is told where its repository is. A git hook gets the first of them.
const TOLD: [&str; 5] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_DISCOVERY_ACROSS_FILESYSTEM",
];

/// The repository `dir` is in, as git finds it; `None` outside any, and for a directory that is gone. An
/// error when it cannot be told.
pub fn of(dir: &Path) -> Result<Option<Repository>> {
    let answer = match read(dir) {
        Ok(Found::Outside) => Ok(None),
        Ok(Found::Inside(repository)) => Ok(Some(repository)),
        Ok(Found::AskGit) => ask(&util::realpath(dir)),
        Err(error) => Err(HarnessError::new(error.to_string())),
    };
    answer.map_err(|error| cannot_tell("which checkout", dir, &error))
}

/// The URL of the repository's `origin`, empty without one. An error when it cannot be told.
pub fn origin(dir: &Path) -> Result<String> {
    answer(dir, &["config", "--get", "remote.origin.url"], &[0, 1])
        .map_err(|error| cannot_tell("what project", dir, &error))
}

fn cannot_tell(what: &str, dir: &Path, why: &HarnessError) -> HarnessError {
    HarnessError::new(format!(
        "cannot tell {what} {} is: {}",
        dir.display(),
        why.message
    ))
}

/// Look for the repository the way git does: here, then in each directory above as far as it may go, and in
/// each for `.git` first, then whether it is a git directory itself.
fn read(dir: &Path) -> io::Result<Found> {
    let start = ours(there(dir, fs::canonicalize(dir)))?.filter(|start| start.is_dir());
    let Some(start) = start else {
        return Ok(Found::Outside);
    };
    if TOLD.iter().any(|name| std::env::var_os(name).is_some()) {
        return Ok(Found::AskGit);
    }
    let ceilings = ceilings();
    let mut started_on = None;
    for at in start.ancestors() {
        if at != start && ceilings.iter().any(|ceiling| ceiling == at) {
            break;
        }
        let device = there(at, fs::metadata(at))?.map(|meta| meta.dev());
        if *started_on.get_or_insert(device) != device {
            break; // git does not leave the file system it started on
        }
        let link = at.join(".git");
        match ours(there(&link, fs::metadata(&link)))? {
            Some(meta) if meta.is_file() => {
                return match named_in(&link, "gitdir: ")? {
                    Some(own) if is_git_dir(&own)? => settle(&own, at, &link),
                    _ => Ok(Found::Outside), // git goes no further than a `.git` that leads nowhere
                };
            }
            Some(meta) if meta.is_dir() && is_git_dir(&link)? => return settle(&link, at, &link),
            // A bare repository, or the inside of `.git`. A setting says whether git reads it.
            _ if ours(is_git_dir(at))? => return Ok(Found::AskGit),
            _ => {}
        }
    }
    Ok(Found::Outside)
}

/// The directories the search does not go up into: `GIT_CEILING_DIRECTORIES`, which an agent's session in a
/// worktree may come with.
fn ceilings() -> Vec<PathBuf> {
    let listed = std::env::var_os("GIT_CEILING_DIRECTORIES").unwrap_or_default();
    let mut as_written = false; // what comes after an empty entry is
    let ceilings = std::env::split_paths(&listed).filter_map(|ceiling| {
        as_written |= ceiling.as_os_str().is_empty();
        if ceiling.is_relative() {
            None
        } else if as_written {
            Some(ceiling)
        } else {
            fs::canonicalize(ceiling).ok()
        }
    });
    ceilings.collect()
}

/// The repository whose git directory is `own`, found through `link` in the directory `at`: the top of the
/// checkout, unless the configuration says otherwise.
fn settle(own: &Path, at: &Path, link: &Path) -> io::Result<Found> {
    // SAFETY: geteuid has no preconditions and cannot fail.
    let me = unsafe { libc::geteuid() };
    for path in [link, own, at] {
        // What belongs to somebody else git reads only when its settings trust it.
        if there(path, fs::symlink_metadata(path))?.is_some_and(|meta| meta.uid() != me) {
            return Ok(Found::AskGit);
        }
    }
    let common = util::realpath(&shared(own)?);
    let own = util::realpath(own);
    let mut settings = vec![text(&own.join("config.worktree"))?];
    // A linked worktree goes by the shared settings only when they give each checkout some of its own.
    let everyone = text(&common.join("config"))?;
    if own == common || everyone.to_lowercase().contains("worktreeconfig") {
        settings.push(everyone);
    }
    let plain = settings.iter().all(|settings| {
        // A value that goes on in the next line is git's to read.
        !settings.lines().any(|line| line.ends_with('\\'))
            && core(settings, "worktree").is_none_or(|tree| util::realpath(&own.join(tree)) == at)
            && core(settings, "bare").is_none_or(|bare| bare.eq_ignore_ascii_case("false"))
    });
    Ok(if plain {
        let top = Some(at.to_path_buf());
        Found::Inside(Repository { common, own, top })
    } else {
        Found::AskGit
    })
}

/// Whether git takes `dir` for a git directory: a HEAD that names a branch or a commit, and the objects and
/// refs, which a linked worktree has in the directory it shares.
fn is_git_dir(dir: &Path) -> io::Result<bool> {
    let head = dir.join("HEAD");
    let names_something = match there(&head, fs::symlink_metadata(&head))? {
        Some(meta) if meta.is_symlink() => {
            there(&head, fs::read_link(&head))?.is_some_and(|branch| branch.starts_with("refs"))
        }
        Some(meta) if meta.is_file() => {
            let head = text(&head)?;
            match head.strip_prefix("ref:") {
                Some(branch) => branch.trim_start().starts_with("refs/"),
                None => {
                    head.len() >= 40 && head.bytes().take(40).all(|byte| byte.is_ascii_hexdigit())
                }
            }
        }
        _ => false,
    };
    if !names_something {
        return Ok(false);
    }
    let shared = shared(dir)?;
    for name in ["objects", "refs"] {
        let part = shared.join(name);
        if !there(&part, fs::metadata(&part))?.is_some_and(|meta| meta.is_dir()) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The directory the git directory `own` shares with the other checkouts: itself, or the one it names.
fn shared(own: &Path) -> io::Result<PathBuf> {
    Ok(named_in(&own.join("commondir"), "")?.unwrap_or_else(|| own.to_path_buf()))
}

/// The path that `file` holds after `lead`, from where the file is; `None` without the file or the lead.
fn named_in(file: &Path, lead: &str) -> io::Result<Option<PathBuf>> {
    let Some(bytes) = there(file, fs::read(file))? else {
        return Ok(None);
    };
    let Some(mut path) = bytes.strip_prefix(lead.as_bytes()) else {
        return Ok(None);
    };
    while let [rest @ .., b'\n' | b'\r'] = path {
        path = rest;
    }
    Ok(Some(file.with_file_name("").join(OsStr::from_bytes(path))))
}

/// The value `core.<key>` has in `settings`, as it is written there; empty when it is only named.
fn core<'a>(settings: &'a str, key: &str) -> Option<&'a str> {
    let mut in_core = false;
    let mut found = None;
    for mut line in settings.lines().map(str::trim) {
        if let Some((section, rest)) = line.strip_prefix('[').and_then(|line| line.split_once(']'))
        {
            in_core = section.eq_ignore_ascii_case("core");
            line = rest.trim(); // a key may follow on the same line
        }
        let (name, value) = line.split_once('=').unwrap_or((line, ""));
        if in_core && name.trim().eq_ignore_ascii_case(key) {
            found = Some(value.trim());
        }
    }
    found
}

/// The text of a file, empty when there is none.
fn text(file: &Path) -> io::Result<String> {
    let bytes = there(file, fs::read(file))?.unwrap_or_default();
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// What a look at `path` found, `None` when nothing is there. That it could not be looked at is an error,
/// which names the path: a repository may well be there.
fn there<T>(path: &Path, looked: io::Result<T>) -> io::Result<Option<T>> {
    match looked {
        Ok(found) => Ok(Some(found)),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(None)
        }
        Err(error) => Err(io::Error::new(
            error.kind(),
            format!("{}: {error}", path.display()),
        )),
    }
}

/// On the way to a repository, what this user may not look at is nothing to them, as it is to git. Once a
/// `.git` is found, it is an error.
fn ours<T: Default>(looked: io::Result<T>) -> io::Result<T> {
    match looked {
        Err(error) if error.kind() == ErrorKind::PermissionDenied => Ok(T::default()),
        looked => looked,
    }
}

/// Git's own answer. A command asks more than once, so an answer is kept for a while. So is a silence: it is
/// not waited for twice.
fn ask(dir: &Path) -> Result<Option<Repository>> {
    type Asked = BTreeMap<PathBuf, (Instant, Result<Option<Repository>>)>;
    static ASKED: Mutex<Asked> = Mutex::new(BTreeMap::new());
    let mut asked = ASKED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((at, known)) = asked.get(dir) {
        if at.elapsed() < util::GIT_TIMEOUT {
            return known.clone();
        }
    }
    let found = by_git(dir);
    asked.insert(dir.to_path_buf(), (Instant::now(), found.clone()));
    found
}

fn by_git(dir: &Path) -> Result<Option<Repository>> {
    // Git says back an option it does not know: `--then` keeps the answers apart, also where a path has a line
    // break.
    let question = [
        "rev-parse",
        "--git-common-dir",
        "--then",
        "--absolute-git-dir",
        "--then",
        "--show-toplevel",
    ];
    // Outside a repository git ends with 128; and where there is no checkout, after it named the first two.
    Ok(said(dir, &answer(dir, &question, &[0, 128])?))
}

/// The repository git named in `out`, asked from `dir`.
fn said(dir: &Path, out: &str) -> Option<Repository> {
    let mut answers = out
        .split("\n--then")
        .map(|answer| answer.trim_start_matches('\n'));
    // Before 2.25, git named an empty top where there is no checkout.
    let mut next = || answers.next().filter(|answer| !answer.is_empty());
    let (common, own) = (dir.join(next()?), dir.join(next()?));
    Some(Repository {
        common: util::realpath(&common),
        own: util::realpath(&own),
        top: next().map(|top| util::realpath(Path::new(top))),
    })
}

/// What git prints when it ends with one of the exit codes that answer the question. Any other end is an
/// error: it could not be started, ran out of time, was killed or broke.
fn answer(dir: &Path, question: &[&str], answers: &[i32]) -> Result<String> {
    let (code, out, error) = util::git_ask(dir, question);
    if answers.contains(&code) {
        return Ok(out);
    }
    let why = match error.as_str() {
        "" if code < 0 => format!("signal {} ended it", -code),
        "" => format!("exit code {code}"),
        _ => util::one_line(&error, 200),
    };
    bail!("git gave no answer ({why})")
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{symlink, PermissionsExt};

    use super::*;
    use crate::paths;
    use crate::testutil::{self, Env};
    use crate::util::TempDir;

    /// Repositories of every kind, and what git says about directories in them: the git directory all
    /// checkouts share, this one's own, and its top. Reading the files gives the same answer, and git has to
    /// be asked only where a `*` stands.
    #[test]
    fn the_files_say_what_git_says() {
        let _env = Env::none();
        let scratch = TempDir::new("gitdir-").unwrap();
        let base = util::realpath(scratch.path());
        let at = |name: &str| base.join(name);
        for name in ["main", "main/inner", "no-tree", "away", "each"] {
            testutil::repository(&at(name));
        }
        for dir in [
            "main/src/deep",
            "main/hollow/.git",
            "main/.git/hooks", // comes with git's template, and there is none for the tests
            "plain/deep",
            "odd/deep",
            "lost",
        ] {
            fs::create_dir_all(at(dir)).unwrap();
        }
        for (dir, command) in [
            // Branches named like settings.
            ("main", "worktree add -q -b worktree ../side"),
            ("main", "worktree add -q -b bare .claude/in"),
            ("main", "config branch.worktree.bare true"),
            ("main", "worktree add -q --detach ../still"),
            (
                "main",
                "-c protocol.file.allow=always submodule --quiet add ./inner sub",
            ),
            ("main", "init -q --separate-git-dir ../apart.git ../apart"),
            ("main", "clone -q --bare . ../bare.git"),
            ("bare.git", "worktree add -q ../of-bare main"),
            ("no-tree", "config core.bare true"),
            ("away", "config core.worktree ../../plain"),
            ("each", "worktree add -q -b own ../each-own"),
            ("each", "config extensions.worktreeConfig true"),
            (
                "each-own",
                "config --worktree core.worktree ../../../../plain",
            ),
        ] {
            let words: Vec<&str> = command.split(' ').collect();
            let (code, _, error) = util::git(&at(dir), &words);
            assert_eq!(code, 0, "git {command}: {error}");
        }
        for (file, line) in [
            ("side/.git", "gitdir: ../main/.git/worktrees/side\r\n"),
            ("odd/.git", "not a link\n"),
            ("lost/.git", "gitdir: ../main/.git/worktrees/lost\n"),
        ] {
            fs::write(at(file), line).unwrap();
        }
        symlink("main/src", at("link")).unwrap();
        fs::create_dir(at("linked")).unwrap();
        symlink("../main/inner/.git", at("linked/.git")).unwrap();

        let layouts = "main main/.git main/.git main
            main/src/deep main/.git main/.git main
            main/hollow main/.git main/.git main
            link/deep main/.git main/.git main
            side main/.git main/.git/worktrees/side side
            still main/.git main/.git/worktrees/still still
            main/.claude/in main/.git main/.git/worktrees/in main/.claude/in
            main/inner main/inner/.git main/inner/.git main/inner
            main/sub main/.git/modules/sub main/.git/modules/sub main/sub
            linked main/inner/.git main/inner/.git linked
            apart apart.git apart.git apart
            of-bare bare.git bare.git/worktrees/of-bare of-bare
            each each/.git each/.git each
            plain/deep
            odd/deep
            lost
            bare.git bare.git bare.git *
            main/.git/hooks main/.git main/.git *
            no-tree no-tree/.git no-tree/.git *
            away away/.git away/.git plain *
            each-own each/.git each/.git/worktrees/each-own plain *
            MAIN/src main/.git main/.git main";
        for layout in layouts.lines().map(str::trim) {
            let mut words: Vec<&str> = layout.split(' ').collect();
            let asks = words.last() == Some(&"*");
            words.truncate(words.len() - usize::from(asks));
            let dir = at(words[0]);
            if words[0] == "MAIN/src" && !dir.exists() {
                continue; // not one directory where the file system tells letter case
            }
            let expected = (words.len() > 1).then(|| Repository {
                common: at(words[1]),
                own: at(words[2]),
                top: words.get(3).map(|top| at(top)),
            });
            assert_eq!(by_git(&dir).unwrap(), expected, "git says of {layout}");
            assert_eq!(of(&dir).unwrap(), expected, "{layout}");
            assert_eq!(read(&dir).unwrap() == Found::AskGit, asks, "{layout}");
        }
        // Git cannot be started in these.
        for gone in [at("gone"), at("main/.git/HEAD")] {
            assert_eq!(of(&gone).unwrap(), None, "{}", gone.display());
        }
    }

    /// This process may live long, and be there when a repository is made, removed or put in another's place.
    #[test]
    fn a_repository_that_comes_or_goes_is_seen_and_git_is_not_asked() {
        let env = Env::none();
        let scratch = TempDir::new("gitdir-").unwrap();
        let place = util::realpath(scratch.path());
        let (near, deep) = (place.join("a"), place.join("a/b"));
        fs::create_dir_all(&deep).unwrap();
        let look = || {
            let mut found = None;
            let asked = testutil::asked_of_git(&env, &place, || found = of(&deep).unwrap());
            assert!(asked.is_empty(), "{asked:?}");
            found
        };
        let checkout = |common: PathBuf, own: PathBuf, top: &Path| {
            let top = Some(top.to_path_buf());
            Some(Repository { common, own, top })
        };
        let whole = |top: &Path| checkout(top.join(".git"), top.join(".git"), top);
        assert_eq!(look(), None);
        testutil::repository(&place);
        assert_eq!(look(), whole(&place), "one was made above it");
        testutil::repository(&near);
        assert_eq!(look(), whole(&near), "and one nearer to it");
        fs::remove_dir_all(near.join(".git")).unwrap();
        assert_eq!(look(), whole(&place), "which is gone again");
        // A linked worktree has a file that names its git directory, and another repository's may take its place.
        fs::remove_dir_all(&near).unwrap();
        for name in ["one", "two"] {
            let shared = place.join(name).join(".git");
            testutil::repository(&place.join(name));
            let add = ["git", "worktree", "add", "-q", "--detach", "../a"];
            testutil::git(&place.join(name), &add);
            fs::create_dir_all(&deep).unwrap();
            let own = shared.join("worktrees/a");
            assert_eq!(look(), checkout(shared, own, &near), "a worktree of {name}");
            fs::remove_dir_all(&near).unwrap();
        }
    }

    #[test]
    fn what_git_says_is_read_right() {
        let _env = Env::none();
        let scratch = TempDir::new("gitdir-").unwrap();
        let base = util::realpath(scratch.path());
        let (strange, elsewhere) = (base.join("two\nlines --then"), base.join("elsewhere"));
        testutil::repository(&strange);
        fs::create_dir(&elsewhere).unwrap();
        let mut expected = Repository {
            common: strange.join(".git"),
            own: strange.join(".git"),
            top: Some(strange.clone()),
        };
        assert_eq!(by_git(&strange).unwrap().as_ref(), Some(&expected));
        assert_eq!(of(&strange).unwrap().as_ref(), Some(&expected));
        let tree = elsewhere.to_string_lossy();
        testutil::git(&strange, &["git", "config", "core.worktree", &tree]);
        expected.top = Some(elsewhere.clone());
        assert_eq!(of(&strange).unwrap().as_ref(), Some(&expected));
        testutil::git(&strange, &["git", "config", "--unset", "core.worktree"]);
        expected.top = Some(strange.clone());
        assert_eq!(of(&strange).unwrap().as_ref(), Some(&expected));
        // Before 2.25, git named an empty top where there is no checkout.
        let old = format!(".git\n--then\n{}\n--then", expected.own.display());
        expected.top = None;
        assert_eq!(said(&strange, &old), Some(expected));
    }

    #[test]
    fn the_search_ends_below_a_ceiling() {
        let mut env = Env::none();
        let scratch = TempDir::new("gitdir-").unwrap();
        let base = util::realpath(scratch.path());
        testutil::repository(&base.join("main"));
        fs::create_dir_all(base.join("main/src/deep")).unwrap();
        symlink("main", base.join("link")).unwrap();
        let here = std::env::current_dir().unwrap();
        let relative = "../".repeat(here.components().count()) + &base.to_string_lossy()[1..];
        for (ceilings, dir, inside) in [
            ("@/main", "main/src/deep", false),
            ("@/main/src", "main/src/deep", false),
            ("@/main", "main", true), // where it starts it looks all the same
            ("@/main/src", "main/src", true),
            ("@/elsewhere:@/link", "main/src", false),
            (":@/link", "main/src", true), // as it is written, that is no directory above
            (":@/main", "main/src", false),
            ("~/main", "main/src", true), // git goes by no relative one
        ] {
            let listed = ceilings.replace('@', &base.to_string_lossy());
            let listed = listed.replace('~', &relative);
            env.set_more("GIT_CEILING_DIRECTORIES", &listed);
            let dir = base.join(dir);
            let found = read(&dir).unwrap();
            assert_eq!(found != Found::Outside, inside, "{ceilings}");
            assert_eq!(of(&dir).unwrap(), by_git(&dir).unwrap(), "{ceilings}");
        }
    }

    #[test]
    fn a_setting_is_read_the_way_git_reads_it() {
        let _env = Env::none();
        let scratch = TempDir::new("gitdir-").unwrap();
        let base = util::realpath(scratch.path());
        testutil::repository(&base);
        let config = base.join(".git/config");
        let kept = fs::read_to_string(&config).unwrap();
        for (settings, asks) in [
            ("[core]\n\tbare = true", true),
            ("[core] bare", true),
            ("[Core]\n\tBARE = Yes # for now", true),
            ("[core]\n\tworktree = \"..\"", true),
            ("[core]\n\tworktree = \\\n..", true),
            ("[core]\n\tbare = true\n\tbare = false", false),
            ("[core]\n\tworktree = ../", false),
            ("[core \"x\"]\n\tbare = true", false),
            ("[remote \"core\"]\n\tworktree = /tmp", false),
        ] {
            fs::write(&config, format!("{kept}{settings}\n")).unwrap();
            assert_eq!(read(&base).unwrap() == Found::AskGit, asks, "{settings}");
            if !asks {
                assert_eq!(of(&base).unwrap(), by_git(&base).unwrap(), "{settings}");
            }
        }
    }

    #[test]
    fn a_repository_that_cannot_be_read_is_not_taken_for_none() {
        let _env = Env::none();
        let scratch = TempDir::new("gitdir-").unwrap();
        let base = util::realpath(scratch.path());
        let (repo, dir) = (base.join("repo"), base.join("repo/src"));
        let digest = |path: &Path| util::digest(&path.to_string_lossy(), 8);
        testutil::repository(&repo);
        fs::create_dir(&dir).unwrap();
        fs::rename(repo.join(".git"), base.join("kept")).unwrap();
        symlink(".git", repo.join(".git")).unwrap(); // there is no end to it
        let expected = format!(
            "cannot tell which checkout {} is: {}/.git: ",
            dir.display(),
            repo.display()
        );
        let error = paths::settled(&dir).unwrap_err().message;
        assert!(error.starts_with(&expected), "{error}");
        // The names it has meanwhile are those of no checkout: not of its path, nor of a main checkout.
        let (place, checkout) = (paths::place(&dir), paths::checkout(&dir));
        assert!(place != digest(&dir) && checkout != digest(&dir));
        assert!(!paths::is_main_checkout(&dir));

        fs::remove_file(repo.join(".git")).unwrap();
        fs::rename(base.join("kept"), repo.join(".git")).unwrap();
        assert!(paths::settled(&dir).is_ok());
        assert_eq!(paths::place(&dir), digest(&repo.join(".git")));
        assert_eq!(paths::checkout(&dir), digest(&repo.join(".git")));
        assert_eq!(paths::checkout(&base), digest(&base), "outside, a path");
    }

    #[test]
    fn what_this_user_may_not_read_is_an_error_only_in_a_repository() {
        // SAFETY: geteuid has no preconditions and cannot fail.
        if unsafe { libc::geteuid() } == 0 {
            return; // who may read everything
        }
        let _env = Env::none();
        let scratch = TempDir::new("gitdir-").unwrap();
        let base = util::realpath(scratch.path());
        testutil::repository(&base.join("repo"));
        fs::create_dir_all(base.join("shut/deep")).unwrap();
        let mode = |dir: &str, mode| {
            fs::set_permissions(base.join(dir), fs::Permissions::from_mode(mode)).unwrap()
        };
        mode("repo/.git", 0);
        mode("shut", 0);
        let (repo, shut) = (of(&base.join("repo")), of(&base.join("shut/deep")));
        mode("repo/.git", 0o755);
        mode("shut", 0o755);
        let error = repo.unwrap_err().message;
        assert!(error.contains(".git/HEAD: Permission denied"), "{error}");
        assert_eq!(shut.unwrap(), None);
    }
}
