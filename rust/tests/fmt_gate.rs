//! The formatting gate holds itself together: the part is still wired into the gate, the debt
//! list still names real files, and the edition is still stated.
//!
//! `scripts/fmt-check.sh` is the check; these are the ways it stops being one without anything
//! going red. A part dropped from `scripts/rust-test.sh` leaves the gate silently unformatted
//! again — the state this replaced — and a debt list that has rotted quietly widens what the
//! ratchet lets through.
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn read(relative: &str) -> String {
    let path = repo().join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Every line of the debt list, with comments and blank lines dropped, as the script reads it.
fn debt() -> Vec<String> {
    read("scripts/fmt-debt.txt")
        .lines()
        .map(|line| line.split('#').next().unwrap().trim().to_string())
        .filter(|line| !line.is_empty())
        .collect()
}

#[test]
fn the_formatting_part_is_wired_into_the_gate() {
    let script = read("scripts/rust-test.sh");
    assert!(
        script.contains("fmt) sh ../scripts/fmt-check.sh ;;"),
        "scripts/rust-test.sh no longer runs scripts/fmt-check.sh for the `fmt` part"
    );
    assert!(
        script.contains("\n    echo fmt\n"),
        "`fmt` is no longer in the list of parts, so the gate never runs it"
    );
    assert!(
        repo().join("scripts/fmt-check.sh").is_file(),
        "scripts/fmt-check.sh is gone"
    );
}

#[test]
fn every_file_on_the_debt_list_exists_and_is_listed_once() {
    let listed = debt();
    let mut sorted = listed.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(
        sorted.len(),
        listed.len(),
        "scripts/fmt-debt.txt names a file twice; the list is a set"
    );
    for path in &listed {
        assert!(
            path.starts_with("rust/") && path.ends_with(".rs"),
            "scripts/fmt-debt.txt: `{path}` is not a repository-relative Rust source path"
        );
        assert!(
            repo().join(path).is_file(),
            "scripts/fmt-debt.txt names `{path}`, which is not in the tree: delete the line"
        );
    }
}

#[test]
fn the_debt_list_is_sorted() {
    let listed = debt();
    let mut sorted = listed.clone();
    sorted.sort();
    assert_eq!(
        listed, sorted,
        "scripts/fmt-debt.txt is not in sorted order"
    );
}

#[test]
fn the_edition_is_stated_for_rustfmt_run_by_hand() {
    // Without it a bare `rustfmt src/lib.rs` assumes 2015 and disagrees with the gate on three
    // files, so the formatter a contributor runs is not the one the gate runs.
    let config = read("rust/rustfmt.toml");
    assert!(
        config
            .lines()
            .any(|line| line.split('#').next().unwrap().trim() == "edition = \"2021\""),
        "rust/rustfmt.toml no longer states edition = \"2021\""
    );
    let manifest = read("rust/Cargo.toml");
    assert!(
        manifest.contains("edition = \"2021\""),
        "rust/Cargo.toml and rust/rustfmt.toml must agree on the edition"
    );
}
