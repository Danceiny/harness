//! The RSI-000 record is read by hand and cited by later experiments, so this holds it to itself:
//! every file in it is named in its report, and every prompt the results claim an attempt ran is
//! there to be read. Nothing here runs the experiment; it checks that the record describes what
//! the directory actually holds.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("repository root")
        .join("experiments/rsi-000")
}

fn files_under(dir: &Path, prefix: &str, out: &mut BTreeSet<String>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .filter_map(Result::ok)
        .collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name().to_string_lossy().to_string();
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if entry.path().is_dir() {
            files_under(&entry.path(), &rel, out);
        } else {
            out.insert(rel);
        }
    }
}

/// `results/evidence/E-20261220-02be62.meta.json` is covered by `results/evidence/*.meta.json`.
fn covered_by_a_glob(readme: &str, rel: &str) -> bool {
    let Some((dir, file)) = rel.rsplit_once('/') else {
        return false;
    };
    let Some((_, ext)) = file
        .split_once('-')
        .map(|(_, rest)| rest)
        .and_then(|r| r.split_once('.'))
    else {
        return false;
    };
    readme.contains(&format!("{dir}/*.{ext}"))
}

#[test]
fn every_file_in_the_rsi000_record_is_named_in_its_report() {
    let dir = root();
    let readme = fs::read_to_string(dir.join("README.md")).expect("RSI-000 README.md");
    let mut files = BTreeSet::new();
    files_under(&dir, "", &mut files);
    let missing: Vec<&String> = files
        .iter()
        .filter(|rel| rel.as_str() != "README.md")
        .filter(|rel| !readme.contains(rel.as_str()) && !covered_by_a_glob(&readme, rel))
        .collect();
    assert!(
        missing.is_empty(),
        "experiments/rsi-000 holds {} file(s) its README.md never names, so a reader cannot tell \
         what they are or which attempt they belong to: {missing:?}. Name each in the report, or \
         remove it.",
        missing.len()
    );
}

#[test]
fn every_prompt_the_results_name_is_in_the_record() {
    let dir = root();
    let results = fs::read_to_string(dir.join("results.json")).expect("RSI-000 results.json");
    let value: serde_json::Value = serde_json::from_str(&results).expect("results.json is JSON");
    let attempts = value["candidate"]["attempts"]
        .as_object()
        .expect("results.json records candidate.attempts");
    assert!(
        !attempts.is_empty(),
        "results.json records no attempt at all"
    );
    for (id, attempt) in attempts {
        let prompt = attempt["prompt"].as_str().unwrap_or_else(|| {
            panic!("attempt {id} records no prompt path");
        });
        assert!(
            dir.join(prompt).is_file(),
            "attempt {id} says it ran {prompt}, which is not in the record",
        );
    }
}
