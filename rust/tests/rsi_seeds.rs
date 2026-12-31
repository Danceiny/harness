//! The shipped replay-seed catalog (`rsi/`) and its command: the catalog stays valid, the generator
//! bundle it writes holds no reference answer, and `harness rsi seeds` reports what `rsi/README.md`
//! says it does. Nothing here touches the real home: every run gets a scratch `HOME` and
//! `HARNESS_HOME`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use harness::rsi_seeds;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the checkout above rust/")
        .to_path_buf()
}

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "harness-rsi-seeds-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|at| at.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(dir.join("home")).unwrap();
    fs::create_dir_all(dir.join("user")).unwrap();
    dir
}

fn run(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_harness"))
        .args(args)
        .current_dir(root())
        .env_clear()
        .env("HARNESS_PATIENCE", "600")
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", dir.join("user"))
        .env("HARNESS_HOME", dir.join("home"))
        .env("LANG", "en_US.UTF-8")
        .env("TZ", "UTC")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("the harness binary runs");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn the_shipped_catalog_validates_with_its_splits_and_groups() {
    let (manifest, joined) = rsi_seeds::validate_catalog(&root().join("rsi"))
        .unwrap_or_else(|error| panic!("the shipped rsi/ catalog is invalid: {}", error.message));
    assert_eq!(joined.len(), 20, "three batches: 4 seeds, then 7, then 9");
    assert_eq!(manifest.exploration.len(), 18);
    assert_eq!(manifest.filter.len(), 0);
    assert_eq!(manifest.holdout.len(), 2);
    assert_eq!(manifest.groups.len(), 19);
    // Both seeds of the brief problem sit in one group; the holdout is the variant.
    let brief_group = manifest
        .groups
        .iter()
        .find(|group| group.id == "brief-default-budget")
        .expect("the brief group");
    assert!(brief_group.variants);
    assert_eq!(brief_group.seeds.len(), 2);
    let holdout: Vec<&rsi_seeds::Joined> = joined
        .iter()
        .filter(|seed| seed.reference.split == "holdout")
        .collect();
    let variant = holdout
        .iter()
        .find(|seed| !seed.reference.variant_of.is_empty())
        .expect("the variant holdout");
    assert_eq!(
        variant.reference.variant_of,
        "brief-default-budget-fits-levels"
    );
    assert_eq!(variant.reference.group, brief_group.id);
    // And one holdout is a problem of its own, so a rotation can swap the hidden seed and not
    // only the inputs around a problem the exploration set is learned on.
    let explored: Vec<&str> = joined
        .iter()
        .filter(|seed| seed.reference.split == "exploration")
        .map(|seed| seed.reference.problem.as_str())
        .collect();
    let independent: Vec<&str> = holdout
        .iter()
        .filter(|seed| {
            seed.reference.variant_of.is_empty()
                && !explored.contains(&seed.reference.problem.as_str())
        })
        .map(|seed| seed.card.id.as_str())
        .collect();
    assert_eq!(
        independent,
        vec!["doctor-disabled-hooks-not-wired"],
        "one holdout problem is independent of exploration"
    );
    // Every card is generator-safe: no answer field, no private marker, no assertion repeated.
    for seed in &joined {
        let raw: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&seed.seed_path).unwrap()).unwrap();
        let problems = rsi_seeds::card_problems(&seed.card, &raw);
        assert!(problems.is_empty(), "{}: {problems:?}", seed.card.id);
        assert!(seed.reference.fix_sha.len() == 40);
        assert!(seed.card.start_sha.len() == 40);
        assert_ne!(seed.card.start_sha, seed.reference.fix_sha);
        assert_ne!(seed.reference.base_tree, seed.reference.fix_tree);
        let script = seed.hidden_dir.join(&seed.reference.acceptance.script);
        assert!(script.is_file(), "{}: hidden script missing", seed.card.id);
        let text = fs::read_to_string(&script).unwrap();
        assert!(
            text.starts_with("#!/bin/sh"),
            "{}: not a shell script",
            seed.card.id
        );
        assert!(
            !text.contains("/Users/") && !text.contains("/home/"),
            "{}",
            seed.card.id
        );
    }
}

#[test]
fn the_shipped_gaps_name_screened_out_candidates_and_gaps() {
    let dir = root().join("rsi");
    let gaps = rsi_seeds::load_gaps(&dir)
        .expect("rsi/gaps.json loads")
        .expect("rsi/gaps.json exists");
    let filtered = gaps["filtered"].as_array().expect("filtered candidates");
    assert!(
        filtered.len() >= 2,
        "screened-out candidates carry reasons: {filtered:?}"
    );
    for entry in filtered {
        assert!(
            entry["reason"]
                .as_str()
                .is_some_and(|reason| reason.len() > 20),
            "{entry}"
        );
    }
    let items = gaps["gaps"].as_array().expect("gaps");
    assert!(items.len() >= 5, "gaps: {items:?}");
    for entry in items {
        assert!(
            entry["area"].is_string() && entry["gap"].is_string(),
            "{entry}"
        );
    }
}

#[test]
fn the_shipped_blind_bundle_carries_no_reference_answer() {
    let dir = root().join("rsi");
    let (_manifest, joined) = rsi_seeds::validate_catalog(&dir).unwrap();
    let out = scratch("bundle").join("blind");
    let bundle = rsi_seeds::write_blind(&out, &joined, "exploration").unwrap();
    assert_eq!(
        bundle.tasks.len(),
        17,
        "exploration minus the holdout and minus the task held back as another task's answer"
    );
    // The history is a chain: the report seed starts at the commit that fixes the ZCode seed, and
    // both are exploration seeds — two start trees whose diff is the ZCode fix. The report seed is
    // held back from the bundle for it, and the bundle says how many, never which.
    assert_eq!(bundle.withheld.len(), 1, "{:?}", bundle.withheld);
    assert_eq!(bundle.withheld[0].0, "report-pyramid-defaults");
    assert!(
        bundle.withheld[0]
            .1
            .contains("seed zcode-integrate-timeout-ms"),
        "{:?}",
        bundle.withheld
    );
    assert!(
        !bundle
            .tasks
            .iter()
            .any(|task| task.card.id == "report-pyramid-defaults"),
        "the held-back task is not written"
    );
    let mut all = String::new();
    let mut files = vec![out.join("manifest.json"), out.join("README.md")];
    for sub in ["tasks", "start"] {
        for entry in fs::read_dir(out.join(sub)).unwrap().flatten() {
            files.push(entry.path());
        }
    }
    assert_eq!(
        files.len(),
        36,
        "manifest, README, 17 tasks, 17 start scripts"
    );
    // A task's own start SHA is visible by design (the generator must export that tree); every
    // other fix SHA, tree hash and commit is not — including the ZCode fix, which is only a start
    // SHA of the seed that was just held back.
    let bundle_starts: Vec<String> = bundle
        .tasks
        .iter()
        .map(|task| task.card.start_sha.clone())
        .collect();
    let withheld_fixes: Vec<String> = joined
        .iter()
        .flat_map(|seed| {
            std::iter::once(seed.reference.fix_sha[..12].to_string()).chain(
                seed.reference
                    .fix_commits
                    .iter()
                    .map(|sha| sha[..12].to_string()),
            )
        })
        .filter(|sha| !bundle_starts.iter().any(|start| start.starts_with(sha)))
        .collect();
    assert!(!withheld_fixes.is_empty(), "some fix SHAs are withheld");
    let zcode_fix = joined
        .iter()
        .find(|seed| seed.card.id == "zcode-integrate-timeout-ms")
        .expect("the zcode seed")
        .reference
        .fix_sha[..12]
        .to_string();
    assert!(
        withheld_fixes.contains(&zcode_fix),
        "the ZCode fix is no longer any bundled task's start SHA: {withheld_fixes:?}"
    );
    for file in &files {
        let text =
            fs::read_to_string(file).unwrap_or_else(|error| panic!("{}: {error}", file.display()));
        all.push_str(&text);
        let lower = text.to_lowercase();
        for seed in &joined {
            assert!(
                !text.contains(&seed.card.id),
                "{}: names a seed id",
                file.display()
            );
            assert!(
                !text.contains(&seed.reference.base_tree[..12])
                    && !text.contains(&seed.reference.fix_tree[..12]),
                "{}: names a tree hash",
                file.display()
            );
            assert!(
                !text.contains("accept.sh"),
                "{}: names the hidden script",
                file.display()
            );
            assert!(
                !text.contains("fix_sha"),
                "{}: carries a forbidden field",
                file.display()
            );
            assert!(
                !text.contains("hidden/"),
                "{}: names the hidden directory",
                file.display()
            );
            for assertion in &seed.reference.acceptance.assertions {
                assert!(
                    !lower.contains(&assertion.to_lowercase()),
                    "{}: repeats a hidden assertion ({assertion})",
                    file.display()
                );
            }
        }
        for sha in &withheld_fixes {
            assert!(
                !text.contains(sha.as_str()),
                "{}: names a fix SHA {sha}",
                file.display()
            );
        }
        assert!(
            !lower.contains("diff --git"),
            "{}: carries a diff",
            file.display()
        );
    }
    // The holdout variant's start exists in exploration through its sibling, not as a task.
    for task in &bundle.tasks {
        assert!(!task.card.id.contains("resume"), "{}", task.card.id);
        assert!(task.blind_id.starts_with("rsi-"));
        assert_eq!(
            task.blind_id.len(),
            12,
            "rsi- plus 8 hex: {}",
            task.blind_id
        );
        assert!(task.card.start_sha.len() == 40);
        assert!(!task.card.task.description.trim().is_empty());
        assert!(!task.card.environment.os.trim().is_empty());
    }
    // The start command exports the starting tree with git archive, with no fix SHA in it.
    for entry in fs::read_dir(out.join("start")).unwrap().flatten() {
        let text = fs::read_to_string(entry.path()).unwrap();
        assert!(text.contains("git -C \"$1\" archive '"), "{text}");
    }
    let _ = fs::remove_dir_all(out.parent().unwrap());
}

#[test]
fn rsi_seeds_prints_the_report_and_json_from_the_command_line() {
    let dir = scratch("report");
    let (code, out, err) = run(
        &dir,
        &[
            "rsi",
            "seeds",
            "--dir",
            root().join("rsi").to_str().unwrap(),
        ],
    );
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("seeds: 20 total — exploration 18 · filter 0 · holdout 2"),
        "{out}"
    );
    assert!(
        out.contains("2 held out, 1 of them independent of exploration"),
        "the report states the sample size in problems: {out}"
    );
    assert!(out.contains("brief-default-budget — problem brief-default-budget-too-small — 2 seed(s), 1 variant(s), variants grouped"), "{out}");
    assert!(out.contains("screened out: 7"), "{out}");
    assert!(out.contains("gaps: "), "{out}");

    let (code, out, err) = run(
        &dir,
        &[
            "rsi",
            "seeds",
            "--report",
            "--dir",
            root().join("rsi").to_str().unwrap(),
        ],
    );
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("holdout:"), "{out}");
    assert!(out.contains("brief-resume-budget-fits-levels"), "{out}");

    let (code, out, err) = run(
        &dir,
        &[
            "rsi",
            "seeds",
            "--json",
            "--dir",
            root().join("rsi").to_str().unwrap(),
        ],
    );
    assert_eq!(code, 0, "{err}");
    let value: serde_json::Value = serde_json::from_str(&out).expect("--json prints JSON");
    assert_eq!(value["seeds"].as_array().unwrap().len(), 20);
    assert_eq!(value["exploration"].as_array().unwrap().len(), 18);
    assert_eq!(value["holdout"].as_array().unwrap().len(), 2);
    for seed in value["seeds"].as_array().unwrap() {
        for key in [
            "id",
            "start_sha",
            "task",
            "environment",
            "source_pr",
            "fix_sha",
            "group",
            "split",
        ] {
            assert!(!seed[key].is_null(), "{key} missing in {seed}");
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rsi_seeds_blind_writes_the_bundle_and_refuses_a_leaking_catalog() {
    let dir = scratch("blind");
    let out = dir.join("bundle");
    let rsi = root().join("rsi");
    let (code, stdout, err) = run(
        &dir,
        &[
            "rsi",
            "seeds",
            "--dir",
            rsi.to_str().unwrap(),
            "--blind",
            out.to_str().unwrap(),
        ],
    );
    assert_eq!(code, 0, "{err}");
    // Seventeen of the eighteen exploration seeds: one starts at the commit that fixes another, so
    // the bundle holds it back rather than hand the generator that fix as a diff.
    assert!(
        stdout.contains("blind bundle: 17 task(s) for exploration"),
        "{stdout}"
    );
    assert!(
        stdout.contains("no reference fix, no hidden assertions"),
        "{stdout}"
    );
    assert!(out.join("tasks").is_dir() && out.join("start").is_dir());
    // The holdout bundle carries only the held-out seeds.
    let holdout_out = dir.join("holdout");
    let (code, stdout, err) = run(
        &dir,
        &[
            "rsi",
            "seeds",
            "--dir",
            rsi.to_str().unwrap(),
            "--blind",
            holdout_out.to_str().unwrap(),
            "--split",
            "holdout",
        ],
    );
    assert_eq!(code, 0, "{err}");
    assert!(
        stdout.contains("blind bundle: 2 task(s) for holdout"),
        "{stdout}"
    );

    // A catalog whose card carries an answer field is refused before anything is written.
    let bad = dir.join("bad-rsi");
    copy_dir(&rsi, &bad);
    let card_path = bad.join("seeds/zcode-integrate-timeout-ms.json");
    let mut card: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&card_path).unwrap()).unwrap();
    card["task"]["description"] = serde_json::Value::String(format!(
        "Use the fix in {}",
        &fs::read_to_string(root().join("rsi/hidden/zcode-integrate-timeout-ms/reference.json"))
            .unwrap()
            .split("\"fix_sha\": \"")
            .nth(1)
            .unwrap()[..12]
    ));
    fs::write(&card_path, serde_json::to_string_pretty(&card).unwrap()).unwrap();
    let bad_out = dir.join("bad-bundle");
    let (code, _stdout, err) = run(
        &dir,
        &[
            "rsi",
            "seeds",
            "--dir",
            bad.to_str().unwrap(),
            "--blind",
            bad_out.to_str().unwrap(),
        ],
    );
    assert_ne!(code, 0);
    assert!(err.contains("fix commit"), "{err}");
    assert!(
        !bad_out.exists(),
        "nothing is written for a leaking catalog"
    );
    let _ = fs::remove_dir_all(&dir);
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let path = entry.path();
        let target = to.join(entry.file_name());
        if path.is_dir() {
            copy_dir(&path, &target);
        } else {
            fs::copy(&path, &target).unwrap();
        }
    }
}
