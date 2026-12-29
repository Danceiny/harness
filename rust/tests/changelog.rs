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
//!
//! The file carries a second check, of the opposite shape. Every check above asks "is something
//! here that should not be?"; none asked "is something gone that should be?". A merge resolved by
//! a script that prefers one side drops the other side's entry, and the file it leaves is sound:
//! nothing is listed twice, nothing sits in a dated section, and both languages lose the same
//! line, so the two files still agree. `nothing_a_merge_joined_is_lost_from_the_changelog` asks
//! the other question, of the merge the working tree is standing on.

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
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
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

/// What to do about a shallow clone, worded once: both checks in this file refuse one, and a
/// contributor who meets either should read the same remedy.
const UNSHALLOW: &str =
    "Run `git fetch --unshallow`; in CI, give `actions/checkout` `fetch-depth: 0`.";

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
        return Some(format!(
            "this is a shallow clone, whose oldest commit appears to add every file whole: \
                 the release commit is not in it, and a search would find the boundary commit \
                 and compare the changelog with itself. {UNSHALLOW}"
        ));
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
/// The crudest shape of a release conflict, and the one nothing caught: the markers themselves,
/// committed.
///
/// On 2026-12-29 a release branch for v0.2.18 was opened carrying an unresolved merge in
/// `CHANGELOG.md` -- `<<<<<<< HEAD`, `=======`, `>>>>>>> origin/main`, committed and pushed. The
/// three checks above read the file's *structure*: sections, headings, which entries a dated
/// section holds. A conflict block is none of those, so all three passed it, and a merge would have
/// put the markers on `main`.
///
/// `=======` is deliberately not looked for: a line of equals signs is how Markdown underlines a
/// heading, and a check that forbade it would be refused by a legitimate document. The two angled
/// markers are unambiguous and never appear in text that means anything else -- no tracked file in
/// this repository held one when this was written.
///
/// The sweep is over everything git tracks, not only the changelogs. A marker committed into source
/// is the same defect and is cheaper to catch here than to read past.
#[test]
fn no_tracked_file_carries_the_markers_of_a_conflict_nobody_finished() {
    let dir = root();
    // Run directly rather than through `git()`, which reads any non-zero status as a failure. For
    // `git grep` that is wrong in the one case this check wants most: 1 means it matched nothing,
    // which is the clean answer, and only 2 or more is an error. Collapsing the two would make a
    // clean repository look like a broken sweep -- or, with the arms the other way round, make a
    // broken sweep look clean, which is how a check comes to pass without having searched.
    //
    // The sweep is of the working tree's tracked files, the state the gate is run on. During a
    // resolution that has not been committed yet, that is exactly when this should fire.
    let out = Command::new("git")
        .args(["grep", "-lE", "^(<<<<<<< |>>>>>>> )", "--", "."])
        .current_dir(&dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git grep could not start");
    let found = match out.status.code() {
        Some(0) => String::from_utf8_lossy(&out.stdout).into_owned(),
        Some(1) => String::new(),
        other => panic!(
            "the sweep for conflict markers could not be made (git grep ended {other:?}): {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
    };
    let files: Vec<&str> = found
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    assert!(
        files.is_empty(),
        "an unfinished merge was committed -- these tracked files still carry conflict markers:\n  {}\n\
         Resolve them, keeping both sides where both belong, and run the gate again.",
        files.join("\n  ")
    );
}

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

// --- the other question: did the merge lose an entry? -------------------------------------------

/// The entry titles under `## [Unreleased]`, in file order.
fn unreleased_entries(text: &str) -> Vec<String> {
    sections(text)
        .into_iter()
        .filter(|(heading, _)| heading.starts_with("[Unreleased]"))
        .flat_map(|(_, entries)| entries)
        .collect()
}

/// Every entry title in the file, under whatever heading. A release moves an entry out of
/// `[Unreleased]` and into a dated section, which is not a loss, so the question this check asks
/// is whether the title is anywhere, not whether it is still where it was.
fn every_entry(text: &str) -> Vec<String> {
    sections(text)
        .into_iter()
        .flat_map(|(_, entries)| entries)
        .collect()
}

/// Entries one side of the merge wrote under `[Unreleased]` and the merged file does not carry.
///
/// Two conditions, and the second is what makes the first usable. A title is reported when it
/// stood under `[Unreleased]` on a side, is nowhere in the merged file — and was not in the file
/// at the merge base either. That last condition is the difference between work a merge lost and
/// work a side chose to drop: an entry both sides already had, gone after the merge, was taken out
/// by an edit somebody wrote, because no resolution of a conflict produces a line neither side
/// touched. An entry that one side *added* and the merge did not carry over is the shape this
/// check exists for, and the shape a resolution that prefers one side leaves behind.
///
/// Measured over the 500 most recent merges on `main` (`git log --merges`), the base condition
/// takes the reports from 25 to 2 in `CHANGELOG.md` and from 25 to 3 in `CHANGELOG.zh-CN.md`. The
/// 23 it drops are all one thing: an entry reworded on one side, whose old title is gone and whose
/// new title every later merge of `main` saw again.
fn dropped_by_the_merge(merged: &str, sides: &[String], at_base: &str) -> Vec<String> {
    let present = every_entry(merged);
    let base = every_entry(at_base);
    let mut dropped: Vec<String> = Vec::new();
    for side in sides {
        for entry in unreleased_entries(side) {
            if !present.contains(&entry) && !base.contains(&entry) && !dropped.contains(&entry) {
                dropped.push(entry);
            }
        }
    }
    dropped
}

/// The commits the merge the working tree stands on joins, or `None` if it stands on no merge.
///
/// Two states, one question. While a merge is being resolved and not committed, the sides are the
/// tips `tips` already names — `HEAD` and `MERGE_HEAD` — and the merged file is the one in the
/// working tree. Once the merge is committed, the sides are `HEAD`'s parents. The uncommitted
/// state is reached through `tips` rather than through a second reading of `.git`, because #570
/// settled where this file looks for the other side of a merge and two answers to that would be
/// one too many.
///
/// `HEAD` with one parent is not a merge and this check then says nothing. That is a real limit,
/// not a formality: a commit written on top of a merge takes the merge out of `HEAD`, and the
/// check stops asking about it.
fn merge_sides(dir: &Path) -> Result<Option<Vec<String>>, String> {
    let tips = tips(dir);
    if tips.len() > 1 {
        let mut sides = Vec::new();
        for tip in tips {
            sides.push(git(dir, &["rev-parse", tip])?.trim().to_string());
        }
        return Ok(Some(sides));
    }
    let line = git(dir, &["rev-list", "--parents", "--max-count=1", "HEAD"])?;
    let parents: Vec<String> = line.split_whitespace().skip(1).map(String::from).collect();
    Ok((parents.len() > 1).then_some(parents))
}

/// One changelog as a commit left it, or an empty file where that commit did not have one. A
/// branch older than a file is a plain fact about history, not something this check may fail over;
/// a commit that *has* the file and will not hand it over is not, so the two are told apart with
/// `cat-file -e` rather than by reading any failure as absence.
fn changelog_at(dir: &Path, commit: &str, file: &str) -> Result<String, String> {
    let path = format!("{commit}:{file}");
    if git(dir, &["cat-file", "-e", &path]).is_err() {
        return Ok(String::new());
    }
    git(dir, &["show", &path]).map_err(|why| format!("{file} as {commit} left it: {why}"))
}

/// Whether a merge lost an entry out of one changelog of the checkout at `dir`. `Err` is the
/// finding, or the reason no finding could be made; `Ok` means either that the merge kept
/// everything or that there is no merge to ask about.
fn check_merge(dir: &Path, file: &str) -> Result<(), String> {
    // Shallowness is asked first and for the same reason as above, with a sharper edge here: in a
    // `git clone --depth 1` the boundary commit is grafted to no parents at all, so `HEAD` — a
    // merge of a pull request, on `main` — reads as an ordinary commit and this check would pass
    // having looked at nothing. Measured on a depth-1 clone of this repository: `git log -1
    // --format=%P` prints an empty line for a commit whose subject is "Merge pull request #574".
    if is_shallow(dir).map_err(|why| format!("{file}: {why}"))? {
        return Err(format!(
            "{file}: this check reads the sides of the merge the working tree stands on, \
             and cannot: this is a shallow clone, whose boundary commit is grafted to no parents, so \
             a merge there reads as an ordinary commit and the check would pass having compared \
             nothing. {UNSHALLOW}\n\
             It is not skipped when it cannot run: a check that passes without looking is worse \
             than none."
        ));
    }
    let Some(sides) = merge_sides(dir).map_err(|why| format!("{file}: {why}"))? else {
        return Ok(());
    };
    let refs: Vec<&str> = sides.iter().map(String::as_str).collect();
    let mut base_args = vec!["merge-base", "--octopus"];
    base_args.extend_from_slice(&refs);
    let base = git(dir, &base_args).map_err(|why| {
        format!(
            "{file}: the sides of this merge have no common ancestor this checkout can name, so \
             there is nothing to read an entry's age against: {why}"
        )
    })?;
    // `--octopus` so that the answer is one commit. Plain `git merge-base A B` prints every best
    // common ancestor, and a criss-cross history has more than one; the first line is taken here
    // as well, so that a second ancestor can never be pasted into a revision.
    let base = base
        .split_whitespace()
        .next()
        .ok_or_else(|| format!("{file}: git merge-base named no commit"))?
        .to_string();
    let merged = std::fs::read_to_string(dir.join(file)).map_err(|err| format!("{file}: {err}"))?;
    let mut texts = Vec::new();
    for side in &sides {
        texts.push(changelog_at(dir, side, file)?);
    }
    let at_base = changelog_at(dir, &base, file)?;
    let dropped = dropped_by_the_merge(&merged, &texts, &at_base);
    if dropped.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{file}: {} stood under ## [Unreleased] on {}, and {} nowhere in the file now.\n\
         A release moves an entry into a dated section, which this check allows; losing it \
         does not. Put the line back under `[Unreleased]`. If the merge dropped it on purpose, \
         or reworded it, say so in a commit of its own on top of the merge, where it is a \
         decision somebody can read rather than a line that went missing.",
        dropped
            .iter()
            .map(|entry| format!("\"{entry}\""))
            .collect::<Vec<_>>()
            .join(", "),
        sides
            .iter()
            .map(|side| side[..12.min(side.len())].to_string())
            .collect::<Vec<_>>()
            .join(" or "),
        if dropped.len() == 1 { "is" } else { "are" },
    ))
}

// The real check, against this checkout. Silent unless the working tree stands on a merge.
#[test]
fn nothing_a_merge_joined_is_lost_from_the_changelog() {
    for file in ["CHANGELOG.md", "CHANGELOG.zh-CN.md"] {
        if let Err(why) = check_merge(&root(), file) {
            panic!("{why}");
        }
    }
}

// The rule itself, on the three shapes that matter, as text: the drop, the release, and the
// deliberate removal it cannot tell from a drop.
#[test]
fn the_checker_tells_a_dropped_entry_from_an_entry_a_release_moved() {
    let at_base = "## [Unreleased]\n\n- **Older work.** Body.\n";
    let branch =
        "## [Unreleased]\n\n- **The branch's own entry.** Body.\n- **Older work.** Body.\n";
    let main = "## [Unreleased]\n\n- **Work from main.** Body.\n- **Older work.** Body.\n";
    let sides = vec![branch.to_string(), main.to_string()];

    // A resolution that kept main's side whole: the branch's entry is simply gone.
    let dropped_it = main;
    assert_eq!(
        dropped_by_the_merge(dropped_it, &sides, at_base),
        vec!["The branch's own entry.".to_string()],
        "the checker missed an entry the merge dropped"
    );

    // Both sides kept, which is what the merge should leave.
    let kept_both = "## [Unreleased]\n\n- **The branch's own entry.** Body.\n- **Work from \
                     main.** Body.\n- **Older work.** Body.\n";
    assert!(
        dropped_by_the_merge(kept_both, &sides, at_base).is_empty(),
        "the checker complains about a merge that kept both sides"
    );

    // A release moved the entries into a dated section. They left `[Unreleased]`, not the file.
    let released = "## [Unreleased]\n\n## [1.0.0] - 2026-01-01\n\n- **The branch's own entry.** \
                    Body.\n- **Work from main.** Body.\n- **Older work.** Body.\n";
    assert!(
        dropped_by_the_merge(released, &sides, at_base).is_empty(),
        "a release moving entries into a dated section is not a loss"
    );

    // An entry both sides already carried, taken out by the merge: not reported. No resolution of
    // a conflict removes a line neither side touched, so somebody wrote that removal. This is the
    // one deliberate removal the check can tell from an accident, and the only one.
    let older_work_gone = "## [Unreleased]\n\n- **The branch's own entry.** Body.\n- **Work from \
                           main.** Body.\n";
    assert!(
        dropped_by_the_merge(older_work_gone, &sides, at_base).is_empty(),
        "an entry that was already in the merge base is not this check's business"
    );

    // And the removal it cannot tell: a side's *new* entry, taken out on purpose while resolving,
    // reads exactly like one the resolution lost. The check reports it, and says in its message
    // how to make a deliberate removal readable.
    assert_eq!(
        dropped_by_the_merge(main, &sides, at_base),
        vec!["The branch's own entry.".to_string()]
    );
}

/// Commit the merge `repository_mid_merge` left staged, so the sides are `HEAD`'s parents rather
/// than `HEAD` and `MERGE_HEAD`. The check must read the same merge either way.
fn commit_the_merge(dir: &Path) {
    assert!(
        run(dir, &["commit", "--no-edit", "-m", "merge main"]),
        "the merge commits"
    );
}

/// The resolution that loses work, and the one this whole check exists for: main's side taken
/// whole, which is what a script that prefers one side leaves. The release's own entry moved into
/// the dated section, legitimately; the branch's entry is gone, and the file it leaves is sound —
/// nothing listed twice, nothing inside a dated section that the release did not write. Every
/// other check in this repository passes on it.
const RESOLVED_BY_DROPPING: &str = RELEASED;

#[test]
fn an_entry_a_merge_dropped_is_caught_before_the_merge_is_committed() {
    let dir = repository_mid_merge("dropped", RESOLVED_BY_DROPPING);
    // The state is the one #570 named: a merge in progress, both tips this tree's history.
    assert_eq!(tips(&dir), vec!["HEAD", "MERGE_HEAD"]);
    let why = check_merge(&dir, "CHANGELOG.md").expect_err("the branch's entry is gone");
    assert!(
        why.contains("The branch's own entry."),
        "the finding names the entry: {why}"
    );
    assert!(
        !why.contains("What the release carried."),
        "the entry the release moved into its dated section is not a loss: {why}"
    );
    // The same tree, with the line put back, is silent — and the older checks stay silent too.
    std::fs::write(dir.join("CHANGELOG.md"), RESOLVED_WELL).expect("a changelog");
    assert_eq!(check_merge(&dir, "CHANGELOG.md"), Ok(()));
    assert_eq!(check(&dir, "CHANGELOG.md"), Ok(()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_entry_a_merge_dropped_is_caught_once_the_merge_is_committed() {
    let dir = repository_mid_merge("dropped-committed", RESOLVED_BY_DROPPING);
    commit_the_merge(&dir);
    assert_eq!(
        tips(&dir),
        vec!["HEAD"],
        "the merge is committed, so there is no MERGE_HEAD"
    );
    let sides = merge_sides(&dir)
        .expect("git answers")
        .expect("HEAD is a merge");
    assert_eq!(sides.len(), 2, "a merge commit has two parents: {sides:?}");
    let why = check_merge(&dir, "CHANGELOG.md").expect_err("the branch's entry is gone");
    assert!(why.contains("The branch's own entry."), "{why}");

    // A commit on top of the merge takes the merge out of HEAD, and the check goes quiet although
    // the entry is still missing. This is the limit, written down rather than left to be found.
    std::fs::write(dir.join("README.md"), "unrelated\n").expect("a file");
    assert!(run(&dir, &["add", "README.md"]));
    assert!(run(&dir, &["commit", "-m", "something else"]));
    assert!(
        merge_sides(&dir).expect("git answers").is_none(),
        "HEAD is no longer a merge"
    );
    assert_eq!(
        check_merge(&dir, "CHANGELOG.md"),
        Ok(()),
        "the check says nothing about a merge HEAD no longer stands on"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_resolution_that_keeps_both_sides_is_not_reported() {
    let dir = repository_mid_merge("kept", RESOLVED_WELL);
    assert_eq!(check_merge(&dir, "CHANGELOG.md"), Ok(()));
    commit_the_merge(&dir);
    assert_eq!(check_merge(&dir, "CHANGELOG.md"), Ok(()));
    let _ = std::fs::remove_dir_all(&dir);
}

// A release commit moves `[Unreleased]` into a dated section, and when it is a merge this check
// reads it like any other. Nothing left the file, so nothing is reported.
#[test]
fn a_release_that_moved_the_entries_into_a_dated_section_is_not_reported() {
    let dir = repository_mid_merge("release", RESOLVED_WELL);
    commit_the_merge(&dir);
    // The release commit on top: every entry under `[Unreleased]` moves into a dated section.
    let dated = "\
# Changelog

## [Unreleased]

## [1.1.0] - 2026-02-02

- **The branch's own entry.** Body.

## [1.0.0] - 2026-01-01

- **What the release carried.** Body.
";
    std::fs::write(dir.join("CHANGELOG.md"), dated).expect("a changelog");
    assert!(run(&dir, &["commit", "-am", "release 1.1.0"]));
    // That release is an ordinary commit, so the check says nothing. Make it a merge, which is how
    // a release prepared on a branch reaches main, and it still says nothing: the entries are in
    // the file, under a dated heading.
    assert!(run(&dir, &["checkout", "-b", "side", "HEAD~1"]));
    std::fs::write(dir.join("README.md"), "a side\n").expect("a file");
    assert!(run(&dir, &["add", "README.md"]));
    assert!(run(&dir, &["commit", "-m", "a side"]));
    assert!(run(&dir, &["checkout", "open-branch"]));
    assert!(
        run(&dir, &["merge", "side", "-m", "merge the side"]),
        "no conflict here"
    );
    let sides = merge_sides(&dir)
        .expect("git answers")
        .expect("HEAD is a merge");
    assert_eq!(sides.len(), 2);
    assert_eq!(
        check_merge(&dir, "CHANGELOG.md"),
        Ok(()),
        "entries a release moved into a dated section are still in the file"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// The guard, against a real shallow clone rather than a description of one. A `git clone
// --depth 1` grafts its boundary commit to no parents, so the merge this check is about reads as
// an ordinary commit: left to answer, the check would find no merge and pass having compared
// nothing. It refuses instead, as the check above refuses one.
#[test]
fn a_shallow_clone_is_refused_rather_than_read_as_no_merge_at_all() {
    let source = repository_mid_merge("shallow", RESOLVED_BY_DROPPING);
    commit_the_merge(&source);
    let shallow = source.with_extension("shallow");
    let _ = std::fs::remove_dir_all(&shallow);
    let url = format!("file://{}", source.display());
    assert!(
        run(
            &source,
            &["clone", "--depth", "1", &url, &shallow.to_string_lossy()]
        ),
        "the shallow clone is made"
    );
    assert!(is_shallow(&shallow).expect("git answers"), "it is shallow");
    assert!(
        merge_sides(&shallow).expect("git answers").is_none(),
        "the boundary commit is grafted to no parents, so the merge is invisible — this is why \
         the check may not answer from a shallow clone"
    );
    let why = check_merge(&shallow, "CHANGELOG.md").expect_err("a shallow clone cannot answer");
    assert!(why.contains("shallow"), "{why}");
    assert!(why.contains("fetch-depth: 0"), "{why}");
    // Whole, the same checkout reports the drop the shallow one could not see.
    let why = check_merge(&source, "CHANGELOG.md").expect_err("the entry is gone");
    assert!(why.contains("The branch's own entry."), "{why}");
    let _ = std::fs::remove_dir_all(&shallow);
    let _ = std::fs::remove_dir_all(&source);
}

// A side older than the file itself hands over nothing, and that is a fact about history rather
// than a failure to report: it reads as an empty changelog. A commit that *has* the file is read,
// so absence is never inferred from a failure.
#[test]
fn a_commit_without_the_file_reads_as_an_empty_changelog() {
    let dir = repository_mid_merge("absent", RESOLVED_WELL);
    commit_the_merge(&dir);
    assert_eq!(
        changelog_at(&dir, "HEAD", "CHANGELOG.zh-CN.md").expect("git answers"),
        "",
        "no side of this repository ever had that file"
    );
    assert!(
        changelog_at(&dir, "HEAD", "CHANGELOG.md")
            .expect("git answers")
            .contains("[Unreleased]"),
        "the file this repository does have is read"
    );
    // A file this merge never saw cannot have lost anything to it, whatever the working tree says.
    std::fs::write(
        dir.join("CHANGELOG.zh-CN.md"),
        "## [Unreleased]\n\n- **New.** Body.\n",
    )
    .expect("a changelog");
    assert_eq!(check_merge(&dir, "CHANGELOG.zh-CN.md"), Ok(()));
    let _ = std::fs::remove_dir_all(&dir);
}
