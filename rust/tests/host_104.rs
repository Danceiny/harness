//! HOST-104 (#104): immutable build-cache reuse and lease-backed frontend services
//! (`experiments/host-104/`).
//!
//! Runs `experiments/host-104/tests/test_host104.py` and `experiments/host-104/replay.sh` with
//! the real binary built by cargo (`CARGO_BIN_EXE_harness`), so the lease/`gc`/task checks hit
//! the product, not a mock. Standard library Python only. Nothing here touches the network or the real home.

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the checkout above rust/")
        .to_path_buf()
}

/// `replay.sh` runs the whole Python suite and then the benchmark, so one run of it answers for both.
#[test]
fn the_host104_tests_and_the_replay_hold() {
    let root = root();
    let script = root.join("experiments/host-104/replay.sh");
    let mut cmd = Command::new("sh");
    cmd.arg(&script).current_dir(&root);
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd.env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"));
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/host-104/replay.sh failed:\n{stdout}\n{stderr}"
    );
    for name in [
        "test_checkout_keeps_the_git_wait_budget_in_the_scratch_environment",
        "test_a_changed_input_misses_and_the_same_inputs_hit",
        "test_a_missing_input_misses_and_compiles_nothing",
        "test_the_cache_is_immutable_and_reused_across_checkouts_with_local_writable_output",
        "test_a_port_leased_for_one_environment_is_not_shared_with_another",
        "test_browser_profiles_and_cookies_are_isolated_by_task_checkout_and_environment",
        "test_an_active_consumer_keeps_its_lease",
        "test_an_unexpired_lease_of_an_open_task_is_kept_but_an_expired_one_is_due",
        "test_a_crashed_owner_is_reclaimed_and_leaves_no_unclaimed_listener",
        "test_reclaim_never_touches_another_engineers_or_an_unregistered_process_or_path",
        "test_an_explicitly_released_lease_is_reclaimed_now",
        "test_a_watcher_exits_when_its_state_directory_is_removed",
        "test_a_dev_server_and_its_listener_exit_when_the_state_directory_is_removed",
        "test_a_browser_exits_when_its_profile_is_removed",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("host104-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=26/26"),
        "unexpected test count: {last}"
    );
    assert!(
        last.contains("unclaimed_listeners=0"),
        "unexpected listeners: {last}"
    );
    assert!(
        last.contains("idle_after=0"),
        "unexpected idle count: {last}"
    );
    assert!(stdout.contains("ok - measured build:"), "{stdout}");
    assert!(stdout.contains("unknown - real Vite"), "{stdout}");
}
