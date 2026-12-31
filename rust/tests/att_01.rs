//! ATT-01 (#155): the read-only human-attention decision queue (`experiments/att-01/`).
//!
//! Runs `experiments/att-01/tests/test_att01.py` and the prototype's `test_decisions.py`
//! (directly and through the old `python3 -B test_decisions.py | python3 -B decisions.py` pipe)
//! with the real binary built by cargo (`CARGO_BIN_EXE_harness`), so the adapter's read-only
//! proof hits the product, not a mock. Standard library Python only; skipped with a message when
//! no python3 is on PATH. Nothing here touches the network or the real home.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
fn the_att01_decision_queue_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the ATT-01 decision queue tests");
        return;
    };
    let root = root();
    let script = root.join("experiments/att-01/tests/test_att01.py");
    let output = Command::new(&python)
        .arg("-B")
        .arg(&script)
        .current_dir(&root)
        .env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"))
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/att-01/tests/test_att01.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("att01 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}\n{stderr}"));
    let counts = summary.trim_start_matches("att01 tests: ").trim();
    let counts = counts.split_whitespace().next().unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert_eq!(passed, total, "not every ATT-01 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 23,
        "expected at least 23 ATT-01 tests (including the real-binary read-only proof), got {passed}:\n{stdout}"
    );
    for name in [
        "test_twenty_event_replay_merges_duplicates_keeps_urgent_and_scopes_independent",
        "test_state_apply_matches_snapshot_on_the_twenty_events",
        "test_ingest_persists_and_a_new_process_show_keeps_pending_and_notified",
        "test_newer_revision_replaces_and_reminds_again",
        "test_notified_suppresses_only_that_exact_revision",
        "test_auth_list_parses_pending_requests_with_independent_scopes",
        "test_pending_requests_map_to_independent_approvals",
        "test_an_answered_request_is_not_pending",
        "test_blocked_paused_stalled_tasks_map_to_blockers_and_active_done_stay_quiet",
        "test_failing_dod_items_map_to_verifications_and_pass_or_duplicate_ones_do_not",
        "test_read_harness_events_maps_fake_outputs_and_calls_only_read_only_commands",
        "test_unreadable_task_list_fails_open_with_a_reason",
        "test_real_harness_read_only_adapter_queue_and_restart",
    ] {
        assert!(
            stdout.contains(name),
            "missing {name} in:\n{stdout}\n{stderr}"
        );
    }
}

#[test]
fn the_old_att01_pipe_still_works() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the ATT-01 prototype pipe test");
        return;
    };
    let root = root();
    let directory = root.join("experiments/att-01");
    // `python3 -B test_decisions.py` (the two public regression tests) still passes.
    let tests = Command::new(&python)
        .args(["-B", "-m", "unittest", "-v", "test_decisions"])
        .current_dir(&directory)
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&tests.stdout);
    let stderr = String::from_utf8_lossy(&tests.stderr);
    assert!(
        tests.status.success(),
        "the prototype regression tests failed:\n{stdout}\n{stderr}"
    );
    assert!(
        stderr.contains("Ran 2 tests"),
        "expected 2 prototype tests:\n{stderr}"
    );
    assert!(
        stdout.contains("ok") || stderr.contains("OK"),
        "{stdout}\n{stderr}"
    );

    // `python3 -B test_decisions.py | python3 -B decisions.py` still prints the 5-row snapshot.
    let replay = Command::new(&python)
        .args(["-B", "test_decisions.py"])
        .current_dir(&directory)
        .stdout(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            let piped = Command::new(&python)
                .args(["-B", "decisions.py"])
                .current_dir(&directory)
                .stdin(child.stdout.take().expect("child stdout"))
                .output()?;
            let _ = child.wait_with_output();
            Ok(piped)
        })
        .expect("python3 pipes");
    let out = String::from_utf8_lossy(&replay.stdout);
    let err = String::from_utf8_lossy(&replay.stderr);
    assert!(replay.status.success(), "the pipe failed:\n{out}\n{err}");
    let rows: serde_json::Value = serde_json::from_str(&out).expect("the pipe prints JSON");
    let rows = rows.as_array().expect("the pipe prints a JSON array");
    assert_eq!(rows.len(), 5, "expected the 5-item snapshot:\n{out}");
    let requests: Vec<&str> = rows
        .iter()
        .map(|row| row["request"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(requests, vec!["V1", "R3", "R1", "R1", "R2"], "{out}");
}
