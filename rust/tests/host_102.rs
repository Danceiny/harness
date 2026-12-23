//! P1-1 (#102): path-selective frontend submodule bootstrap, gitlink checks, pinned frozen
//! installs, shared pnpm content store with checkout-local writable trees, reuse key, serialized
//! population, atomic publish and producer-failure tolerance (`experiments/host-102/`).
//!
//! Runs `experiments/host-102/tests/test_host102.py` and `experiments/host-102/replay.sh` with
//! Python 3, Git and (when present) real pnpm 10.15.1. The fixture is local and offline: bare Git
//! repositories reached through `file://`, deterministic local tarballs and a lockfile accepted
//! by real pnpm 10.15.1. Standard library Python only; skipped with a message when no python3 is
//! on PATH. Nothing here touches the network or the real home.

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the checkout above rust/")
        .to_path_buf()
}

fn python() -> Option<String> {
    ["python3", "/usr/bin/python3"]
        .into_iter()
        .find(|program| {
            Command::new(program)
                .arg("--version")
                .output()
                .map(|out| out.status.success())
                .unwrap_or(false)
        })
        .map(str::to_string)
}

#[test]
fn the_host102_bootstrap_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the host-102 bootstrap tests");
        return;
    };
    let script = root().join("experiments/host-102/tests/test_host102.py");
    let mut cmd = Command::new(&python);
    cmd.arg(&script).current_dir(root());
    let output = cmd.output().expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/host-102/tests/test_host102.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("host102 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("host102 tests: ").trim();
    let (passed, rest) = counts.split_once('/').unwrap_or(("0", "0"));
    let (total, skipped) = rest
        .split_once(" passed")
        .map(|(total, tail)| (total, tail.trim().trim_start_matches(',').trim()))
        .unwrap_or(("0", ""));
    let passed: usize = passed.parse().unwrap_or(0);
    let total: usize = total.parse().unwrap_or(0);
    let skipped: usize = skipped
        .trim_end_matches(" skipped")
        .trim()
        .parse()
        .unwrap_or(0);
    assert_eq!(
        passed + skipped,
        total,
        "not every host-102 test passed: {summary}"
    );
    assert!(
        passed >= 23,
        "expected at least 23 host-102 tests to run (one real-pnpm test may skip without pnpm 10.15.1), got {passed}:\n{stdout}"
    );
    for name in [
        "test_select_initializes_only_the_named_path_at_its_gitlink",
        "test_select_reports_local_uncommitted_edits",
        "test_select_stops_on_conflicting_local_edits_instead_of_overwriting",
        "test_select_moves_a_clean_submodule_to_the_recorded_gitlink",
        "test_two_revisions_switch_and_reuse_their_own_cache_entries",
        "test_dirty_content_changes_the_key_and_a_second_checkout_misses",
        "test_conflicting_dirty_edit_stops_install_before_touching_the_tree",
        "test_abi_mismatch_is_a_key_miss_and_rebuilds_the_addon",
        "test_producer_killed_mid_install_leaves_no_half_entry_and_next_run_recovers",
        "test_a_failing_postinstall_is_not_published_and_does_not_poison_the_store",
        "test_an_incomplete_entry_left_by_a_crash_is_ignored_and_replaced",
        "test_serialized_population_waits_for_the_holder_and_then_hits",
        "test_backend_task_initializes_no_submodule_and_writes_no_store_or_cache",
        "test_missing_inputs_are_a_miss_and_named",
        "test_each_declared_input_changes_the_key",
        "test_environment_enters_only_when_relevant_and_secrets_never_enter",
        "test_content_store_is_shared_by_hardlink_while_writable_trees_are_checkout_local",
        "test_symlinks_are_recreated_on_a_cache_hit_and_live_in_the_checkout",
        "test_frozen_offline_install_is_used_and_pnpm_is_pinned",
        "test_secret_environment_values_do_not_appear_in_logs_or_manifests",
        "test_bench_reports_cold_warm_and_unique_disk_and_marks_simulated",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_host102_replay_runs_end_to_end() {
    let root = root();
    let script = root.join("experiments/host-102/replay.sh");
    let mut cmd = Command::new("sh");
    cmd.arg(&script).current_dir(&root);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/host-102/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("");
    assert!(
        last.starts_with("host102-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=24/24") || last.contains("tests=23/24 skip=1"),
        "unexpected test count: {last}"
    );
    assert!(stdout.contains("ok - bench fake (simulated):"), "{stdout}");
    assert!(stdout.contains("cold="), "{stdout}");
    assert!(stdout.contains("warm_new="), "{stdout}");
    assert!(stdout.contains("unique_bytes="), "{stdout}");
}
