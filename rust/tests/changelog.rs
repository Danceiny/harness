//! A dated changelog section is history: once a release has named what it carried, nothing may be
//! added to it.
//!
//! `rust/tests/docs.rs` already catches the two shapes a release conflict takes inside one file: the
//! same entry twice in a section, and an entry under `[Unreleased]` that a dated section also holds.
//! It cannot catch the third, which reached `main` green on 2026-12-25 (#336, fixed in #343): v0.2.9
//! was cut, moving `[Unreleased]` into `## [0.2.9] - 2026-12-25`, and the auto-merge of a branch
//! open across that release put the branch's own unreleased entry *inside* the dated section. The
//! release notes then claimed nine replay seeds that v0.2.9 does not contain.
//!
//! No reading of the file alone can see that: an entry inside a dated section is textually
//! indistinguishable from the entries the release really carried, and neither the date on the
//! heading nor the version in `Cargo.toml` says which entries were there. What does say it is the
//! release commit itself, whose `CHANGELOG.md` holds that section as the release wrote it. So this
//! check reads one blob out of git history, and when history is not there to read it says so and
//! fails rather than passing on a check it could not make.
//!
//! History here means the commits *this working tree is built on*, which during a merge that has
//! not been committed yet is `HEAD` **and** `MERGE_HEAD`. That is not a corner: CONTRIBUTING.md
//! tells a contributor whose branch is open across a release to merge `main`, resolve both
//! changelogs by hand and run the gate — and the moment it names is the moment this check matters
//! most, because the entry it hunts is still cheap to move. Searching `HEAD` alone, the check found
//! nothing there and reported that the section had never been committed; it had, on the other side
//! of the merge being resolved. The state, the sweep over the gate and the negative probes are in
//! the changelog entry for this change.

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the checkout above rust/")
        .to_path_buf()
}

/// The `## ` headings of one changelog, each with the titles of the entries under it, in file order.
fn sections(text: &str) -> Vec<(String, Vec<String>)> {
    let mut sections: Vec<(String, Vec<String>)> = Vec::new();
    for line in text.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            sections.push((heading.trim().to_string(), Vec::new()));
        } else if let Some(entry) = line.strip_prefix("- ") {
            let title = entry
                .strip_prefix("**")
                .and_then(|rest| rest.split_once("**").map(|(title, _)| title.to_string()))
                .unwrap_or_else(|| entry.trim().to_string());
            if let Some((_, entries)) = sections.last_mut() {
                entries.push(title);
            }
        }
    }
    sections
}

/// The heading of the newest dated section: the first `## ` that is not `[Unreleased]`. A branch
/// open across a release conflicts against that section and no other, so it is the one a merge can
/// write into.
fn newest_dated_section(text: &str) -> Option<String> {
    sections(text)
        .into_iter()
        .map(|(heading, _)| heading)
        .find(|heading| !heading.starts_with("[Unreleased]"))
}

fn entries_under(text: &str, heading: &str) -> Vec<String> {
    sections(text)
        .into_iter()
        .find(|(name, _)| name == heading)
        .map(|(_, entries)| entries)
        .unwrap_or_default()
}

/// Entries that stand under `heading` now and did not when the release wrote that section. An entry
/// whose title was edited since reads as one of these too, which is the same finding: a dated
/// section changed after it was dated.
fn added_since_the_release(now: &str, at_release: &str, heading: &str) -> Vec<String> {
    let released = entries_under(at_release, heading);
    entries_under(now, heading)
        .into_iter()
        .filter(|entry| !released.contains(entry))
        .collect()
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|err| format!("git {} could not start: {err}", args.join(" ")))?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The commits this working tree is built on: `HEAD`, and the other side of a merge that has not
/// been committed yet.
///
/// A merge conflict is resolved in the working tree and the gate is run *before* the merge is
/// committed; CONTRIBUTING.md asks for exactly that when a release lands on `main` while a branch
/// is open, because both changelogs conflict every time. In that state the release commit that
/// dated the newest section is reachable from `MERGE_HEAD` and not from `HEAD`, so a search of
/// `HEAD` alone finds nothing — and the check then reports the one thing that is certainly untrue,
/// that the section was never committed.
///
/// The search stops at these two tips on purpose. `--all` would answer more often, by reading a
/// changelog out of some other branch; what that blob says a release carried is that branch's
/// claim, not this tree's history, and the check would be comparing against a guess.
fn tips(dir: &Path) -> Vec<&'static str> {
    let mut tips = vec!["HEAD"];
    if git(dir, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]).is_ok() {
        tips.push("MERGE_HEAD");
    }
    tips
}

/// Why this checkout cannot answer what a release carried, if it cannot. A shallow clone is the
/// case that matters and the one that lies: its oldest commit appears to add every file whole, so
/// the search below finds *that* commit and the check compares the file with itself and passes
/// having looked at nothing. So shallowness is asked about first, and separately.
fn why_history_cannot_answer(
    is_shallow: bool,
    dating: Option<&str>,
    tips: &[&str],
) -> Option<String> {
    if is_shallow {
        return Some(
            "this is a shallow clone, whose oldest commit appears to add every file whole: the \
             release commit is not in it, and a search would find the boundary commit and compare \
             the changelog with itself. Run `git fetch --unshallow`; in CI, give \
             `actions/checkout` `fetch-depth: 0`."
                .to_string(),
        );
    }
    if dating.is_none() {
        return Some(format!(
            "the history is whole, and nothing reachable from {} writes that heading into the \
             file. Those are the commits this working tree is built on, and the search goes no \
             further on purpose: a changelog read out of a branch this tree does not reach would \
             say what that line of work released, not this one. So either the section is not \
             committed yet — a release being prepared in the working tree — or it came from a \
             side this tree does not reach, such as a `git merge --squash`, or the file was \
             renamed since, which `git log -- <path>` does not follow. Committing the section, or \
             the merge that brought it, lets this check answer.",
            tips.join(" and "),
        ));
    }
    None
}

fn is_shallow(dir: &Path) -> Result<bool, String> {
    Ok(git(dir, &["rev-parse", "--is-shallow-repository"])?.trim() == "true")
}

/// The commit that introduced `heading` into `file`: the oldest one in which the count of that
/// string changed, which is the one that wrote it.
fn commit_that_dated(
    dir: &Path,
    file: &str,
    heading: &str,
    tips: &[&str],
) -> Result<Option<String>, String> {
    let needle = format!("-S## {heading}");
    let mut args = vec![
        "log",
        "--reverse",
        "--format=%H",
        "--max-count=400",
        &needle,
    ];
    args.extend_from_slice(tips);
    args.push("--");
    args.push(file);
    let log = git(dir, &args)?;
    Ok(log.split_whitespace().next().map(|sha| sha.to_string()))
}

/// The whole check over one changelog of the checkout at `dir`: `Err` is the finding, or the reason
/// no finding could be made. The real gate below and the scratch repositories further down run this
/// same function, so a repository built to reproduce a state exercises the code that ran in it.
fn check(dir: &Path, file: &str) -> Result<(), String> {
    let now = std::fs::read_to_string(dir.join(file)).map_err(|err| format!("{file}: {err}"))?;
    let heading = newest_dated_section(&now)
        .ok_or_else(|| format!("{file} has no dated section under a `## ` heading"))?;
    let shallow = is_shallow(dir).map_err(|why| format!("{file}: {why}"))?;
    let tips = tips(dir);
    let dated =
        commit_that_dated(dir, file, &heading, &tips).map_err(|why| format!("{file}: {why}"))?;
    if let Some(why) = why_history_cannot_answer(shallow, dated.as_deref(), &tips) {
        return Err(format!(
            "{file}: this check needs one blob out of git history and cannot read it: {why}\n\
             It is not skipped when it cannot run: a check that passes without looking is worse \
             than none."
        ));
    }
    let dated = dated.expect("a dating commit, since history can answer");
    let at_release = git(dir, &["show", &format!("{dated}:{file}")])
        .map_err(|why| format!("{file} as {dated} left it: {why}"))?;
    let added = added_since_the_release(&now, &at_release, &heading);
    if added.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{file}: {} stands under ## {heading}, which {} wrote without it.\n\
         A release moves `[Unreleased]` into a dated section; a branch open across that release \
         merges its own unreleased entry into the dated one, where it reads as something that \
         version shipped. Move it to the top of `[Unreleased]`, where the work is.",
        added
            .iter()
            .map(|entry| format!("\"{entry}\""))
            .collect::<Vec<_>>()
            .join(", "),
        &dated[..12.min(dated.len())],
    ))
}

// The real check, against this checkout.
#[test]
fn nothing_was_added_to_the_newest_release_after_it_was_dated() {
    for file in ["CHANGELOG.md", "CHANGELOG.zh-CN.md"] {
        if let Err(why) = check(&root(), file) {
            panic!("{why}");
        }
    }
}

// The detector itself, on the shape that reached main: the entry sits in the dated section, once,
// and nowhere else — so neither of docs.rs's two checks sees it.
#[test]
fn the_checker_catches_an_entry_merged_into_a_dated_section() {
    let at_release = "\
## [Unreleased]

### Added

## [0.2.9] - 2026-12-25

### Added

- **A thing v0.2.9 shipped.** It did.
- **Another thing v0.2.9 shipped.** That too.
";
    let now = "\
## [Unreleased]

### Added

- **A thing added after the release.** Which belongs here.

## [0.2.9] - 2026-12-25

### Added

- **A thing v0.2.9 shipped.** It did.
- **Nine more replay seeds.** Merged into the release section by mistake.
- **Another thing v0.2.9 shipped.** That too.
";
    assert_eq!(
        added_since_the_release(now, at_release, "[0.2.9] - 2026-12-25"),
        vec!["Nine more replay seeds.".to_string()],
        "the checker missed an entry merged into a dated section"
    );
    assert!(
        added_since_the_release(at_release, at_release, "[0.2.9] - 2026-12-25").is_empty(),
        "the checker complains about a release that still holds what it released"
    );
    let moved_out = "\
## [Unreleased]

### Added

- **Nine more replay seeds.** Where it belongs.

## [0.2.9] - 2026-12-25

### Added

- **A thing v0.2.9 shipped.** It did.
- **Another thing v0.2.9 shipped.** That too.
";
    assert!(
        added_since_the_release(moved_out, at_release, "[0.2.9] - 2026-12-25").is_empty(),
        "moving the entry under [Unreleased] is the fix, and the checker should accept it"
    );
}

// An edited released entry reads as an addition. That is the finding, not a false one: the entry a
// version shipped is what that version shipped.
#[test]
fn the_checker_reads_an_edited_released_entry_as_a_change_to_history() {
    let at_release = "## [0.2.9] - 2026-12-25\n\n- **As released.** Body.\n";
    let edited = "## [0.2.9] - 2026-12-25\n\n- **As released, reworded.** Body.\n";
    assert_eq!(
        added_since_the_release(edited, at_release, "[0.2.9] - 2026-12-25"),
        vec!["As released, reworded.".to_string()]
    );
}

#[test]
fn the_newest_dated_section_is_the_one_a_merge_can_reach() {
    let text = "## [Unreleased]\n\n## [0.2.9] - 2026-12-25\n\n## [0.2.8] - 2026-12-24\n";
    assert_eq!(
        newest_dated_section(text).as_deref(),
        Some("[0.2.9] - 2026-12-25")
    );
    assert_eq!(newest_dated_section("## [Unreleased]\n"), None);
}

// The guard on its own: a shallow clone is refused before the search, because the search would
// answer and answer wrongly. Measured on a `git clone --depth 1` of this repository: the lookup
// returns the boundary commit, whose changelog is today's, so the comparison is empty.
#[test]
fn a_shallow_clone_is_refused_rather_than_answered() {
    let boundary = Some("afaab45dd48f36d98ce5616dca3739cf67130ae9");
    let why = why_history_cannot_answer(true, boundary, &["HEAD"])
        .expect("a shallow clone cannot answer");
    assert!(why.contains("shallow"), "{why}");
    assert!(why.contains("fetch-depth: 0"), "{why}");
    assert!(
        why_history_cannot_answer(false, boundary, &["HEAD"]).is_none(),
        "a whole history that found the commit can answer"
    );
    // What it could not read is named by the tips it read, and it claims nothing beyond them.
    let why = why_history_cannot_answer(false, None, &["HEAD", "MERGE_HEAD"])
        .expect("no commit, no answer");
    assert!(why.contains("HEAD and MERGE_HEAD"), "{why}");
    assert!(
        !why.contains("never committed"),
        "the section may well be committed on a tip this search did not reach: {why}"
    );
}

// --- the state the gate is run in: a merge that is not committed yet ----------------------------

/// A git command in a scratch repository, with the machine's own git configuration kept out of it.
/// Returns whether it succeeded, because the merge below is meant to conflict.
fn run(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=probe",
            "-c",
            "user.email=probe@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git runs")
        .status
        .success()
}

const BEFORE_THE_RELEASE: &str = "\
# Changelog

## [Unreleased]

- **What the release carried.** Body.
";

const RELEASED: &str = "\
# Changelog

## [Unreleased]

## [1.0.0] - 2026-01-01

- **What the release carried.** Body.
";

/// What the branch's own entry looks like when the conflict is resolved as CONTRIBUTING.md says.
const RESOLVED_WELL: &str = "\
# Changelog

## [Unreleased]

- **The branch's own entry.** Body.

## [1.0.0] - 2026-01-01

- **What the release carried.** Body.
";

/// And the mistake this whole check exists to catch: keeping both sides of the conflict puts the
/// branch's entry inside the section the release already dated.
const RESOLVED_BADLY: &str = "\
# Changelog

## [Unreleased]

## [1.0.0] - 2026-01-01

- **What the release carried.** Body.
- **The branch's own entry.** Body.
";

/// A repository stopped where a contributor runs the gate: a branch that was open across a release,
/// `main` merged into it, both changelogs resolved by hand, nothing committed yet.
fn repository_mid_merge(name: &str, resolution: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "harness-changelog-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|at| at.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    let write = |text: &str| std::fs::write(dir.join("CHANGELOG.md"), text).expect("a changelog");
    assert!(
        run(&dir, &["init", "--initial-branch=main", "."]),
        "git init"
    );
    write(BEFORE_THE_RELEASE);
    assert!(run(&dir, &["add", "CHANGELOG.md"]));
    assert!(run(&dir, &["commit", "-m", "start"]));
    // The branch, opened before the release and carrying one entry of its own.
    assert!(run(&dir, &["checkout", "-b", "open-branch"]));
    write(&BEFORE_THE_RELEASE.replace(
        "## [Unreleased]\n",
        "## [Unreleased]\n\n- **The branch's own entry.** Body.\n",
    ));
    assert!(run(&dir, &["commit", "-am", "the branch's entry"]));
    // The release, cut on main while that branch was open.
    assert!(run(&dir, &["checkout", "main"]));
    write(RELEASED);
    assert!(run(&dir, &["commit", "-am", "release 1.0.0"]));
    // The merge the contributor is told to make, left exactly where the gate is run.
    assert!(run(&dir, &["checkout", "open-branch"]));
    assert!(
        !run(&dir, &["merge", "main", "-m", "merge main"]),
        "the changelog is meant to conflict"
    );
    write(resolution);
    assert!(run(&dir, &["add", "CHANGELOG.md"]));
    dir
}

#[test]
fn a_release_section_a_merge_brought_in_is_read_before_the_merge_is_committed() {
    let dir = repository_mid_merge("good", RESOLVED_WELL);
    assert_eq!(
        tips(&dir),
        vec!["HEAD", "MERGE_HEAD"],
        "a merge is in progress, so both sides are this tree's history"
    );
    assert!(
        commit_that_dated(&dir, "CHANGELOG.md", "[1.0.0] - 2026-01-01", &["HEAD"])
            .expect("git answers")
            .is_none(),
        "HEAD alone cannot reach the release commit — this is the blindness being fixed"
    );
    assert!(
        commit_that_dated(&dir, "CHANGELOG.md", "[1.0.0] - 2026-01-01", &tips(&dir))
            .expect("git answers")
            .is_some(),
        "the release commit is reachable from MERGE_HEAD"
    );
    // A resolution done as CONTRIBUTING.md says is not a finding.
    assert_eq!(check(&dir, "CHANGELOG.md"), Ok(()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_entry_merged_into_the_dated_section_is_caught_before_the_merge_is_committed() {
    let dir = repository_mid_merge("bad", RESOLVED_BADLY);
    let why = check(&dir, "CHANGELOG.md").expect_err("the entry sits inside the dated section");
    assert!(
        why.contains("The branch's own entry."),
        "the finding names the entry: {why}"
    );
    assert!(
        why.contains("[1.0.0] - 2026-01-01"),
        "and the section it stands under: {why}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
