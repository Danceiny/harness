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

fn git(args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(root())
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

/// Why this checkout cannot answer what a release carried, if it cannot. A shallow clone is the
/// case that matters and the one that lies: its oldest commit appears to add every file whole, so
/// the search below finds *that* commit and the check compares the file with itself and passes
/// having looked at nothing. So shallowness is asked about first, and separately.
fn why_history_cannot_answer(is_shallow: bool, dating: Option<&str>) -> Option<String> {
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
        return Some(
            "no commit in this history writes that heading into the file, although the history is \
             whole. Either the section was never committed, or the file was renamed across it."
                .to_string(),
        );
    }
    None
}

fn is_shallow() -> Result<bool, String> {
    Ok(git(&["rev-parse", "--is-shallow-repository"])?.trim() == "true")
}

/// The commit that introduced `heading` into `file`: the oldest one in which the count of that
/// string changed, which is the one that wrote it.
fn commit_that_dated(file: &str, heading: &str) -> Result<Option<String>, String> {
    let needle = format!("## {heading}");
    let log = git(&[
        "log",
        "--reverse",
        "--format=%H",
        "--max-count=400",
        &format!("-S{needle}"),
        "--",
        file,
    ])?;
    Ok(log.split_whitespace().next().map(|sha| sha.to_string()))
}

// The real check, against this checkout.
#[test]
fn nothing_was_added_to_the_newest_release_after_it_was_dated() {
    for file in ["CHANGELOG.md", "CHANGELOG.zh-CN.md"] {
        let now = std::fs::read_to_string(root().join(file)).expect("a changelog");
        let heading = newest_dated_section(&now)
            .unwrap_or_else(|| panic!("{file} has no dated section under a `## ` heading"));
        let shallow = is_shallow().unwrap_or_else(|why| panic!("{file}: {why}"));
        let dated = commit_that_dated(file, &heading).unwrap_or_else(|why| panic!("{file}: {why}"));
        if let Some(why) = why_history_cannot_answer(shallow, dated.as_deref()) {
            panic!(
                "{file}: this check needs one blob out of git history and cannot read it: {why}\n\
                 It is not skipped when it cannot run: a check that passes without looking is worse \
                 than none."
            );
        }
        let dated = dated.expect("a dating commit, since history can answer");
        let at_release = git(&["show", &format!("{dated}:{file}")])
            .unwrap_or_else(|why| panic!("{file} as {dated} left it: {why}"));
        let added = added_since_the_release(&now, &at_release, &heading);
        assert!(
            added.is_empty(),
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
        );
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
    let why = why_history_cannot_answer(true, boundary).expect("a shallow clone cannot answer");
    assert!(why.contains("shallow"), "{why}");
    assert!(why.contains("fetch-depth: 0"), "{why}");
    assert!(
        why_history_cannot_answer(false, boundary).is_none(),
        "a whole history that found the commit can answer"
    );
    let why = why_history_cannot_answer(false, None).expect("no commit, no answer");
    assert!(why.contains("never committed") || why.contains("renamed"), "{why}");
}
