//! REC-08 (#503): agent liveness classification, confirmed-exit takeover, deduplicated alerts
//! and escalation (`experiments/rec-08/`).
//!
//! Runs `experiments/rec-08/tests/test_rec08.py` (the classifier, the watchdog, redaction,
//! offline replay and 10 isolated real child-process checks) and `experiments/rec-08/replay.sh`,
//! whose last line is assertable (`rec08-replay-ok …`). Holds the pure Rust classifier in
//! `harness::liveness` to the Python reference model: the same signals give the same state,
//! reason, delivery proof, error signal and silence measurement. Standard library Python only;
//! skipped with a message when no python3 is on PATH. Nothing here touches the network, the real
//! clock of the judge or the real home.

use chrono::{DateTime, Duration, TimeZone, Utc};
use harness::liveness::{self, Signal};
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

fn moment(minutes: i64) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap() + Duration::minutes(minutes)
}

#[test]
fn the_rec08_tests_hold_and_the_replay_reaches_its_last_line() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the REC-08 tests");
        return;
    };
    let root = root();
    let path = std::env::var("PATH").unwrap_or_default();
    let tests = Command::new(&python)
        .arg("-B")
        .arg(root.join("experiments/rec-08/tests/test_rec08.py"))
        .current_dir(&root)
        .env("PATH", &path)
        .env_remove("REC08_IN_REPLAY")
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&tests.stdout);
    let stderr = String::from_utf8_lossy(&tests.stderr);
    assert!(
        tests.status.success(),
        "experiments/rec-08/tests/test_rec08.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("rec08 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}\n{stderr}"));
    let counts = summary.trim_start_matches("rec08 tests: ").trim();
    let (passed, rest) = counts.split_once('/').unwrap_or(("0", "0 passed"));
    let total = rest.split_whitespace().next().unwrap_or("0");
    assert_eq!(passed, total, "not every REC-08 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 88,
        "expected at least 88 REC-08 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_delivery_with_checks_passed_is_completed",
        "test_tool_calls_are_not_delivery_proof",
        "test_failed_checks_void_a_delivery_claim",
        "test_result_is_error_with_exit_zero_is_explicit_error",
        "test_non_zero_exit_is_explicit_error",
        "test_exit_zero_without_delivery_is_lost_work",
        "test_a_live_pid_overrides_a_confirmed_exit",
        "test_silence_past_the_stall_window_is_no_progress",
        "test_lane_updated_is_the_reference_when_progress_is_missing",
        "test_a_lost_executor_alerts_first_then_waits_and_takes_over",
        "test_the_same_failure_alerts_only_once",
        "test_a_restarted_watch_does_not_realert_the_same_failure",
        "test_unconfirmed_exit_escalates_and_never_preempts",
        "test_a_human_stop_is_never_taken_over",
        "test_stale_signal_after_takeover_changes_nothing",
        "test_a_second_failure_is_a_new_execution_instance",
        "test_backoff_doubles_per_generation",
        "test_the_carried_record_is_an_allow_list",
        "test_every_credential_shape_is_redacted",
        "test_the_watch_reads_no_clock_opens_no_file_and_starts_no_process",
        "test_every_synthetic_scenario_matches_its_expectation",
        "test_no_synthetic_event_leaks_a_prompt_or_credential",
        "test_comments_only_never_confirms_exit_and_so_never_takes_over",
        "test_host_checks_confirms_exit_and_takes_over_the_same_work_item",
        "test_the_real_child_process_checks_pass",
        "test_real_execution_is_kept_apart_from_historical_replay",
        "test_the_committed_results_are_what_a_fresh_run_gives",
        "test_a_clean_process_gives_the_same_digest",
    ] {
        assert!(
            stdout.contains(&format!("ok - {name}\n")),
            "missing REC-08 test {name} in:\n{stdout}"
        );
    }
    assert!(
        stdout.contains("rec08 real_exec: 10/10 passed"),
        "isolated real child-process checks did not all pass:\n{stdout}"
    );

    let replay = Command::new("sh")
        .arg(root.join("experiments/rec-08/replay.sh"))
        .current_dir(&root)
        .env("PATH", &path)
        .env_remove("REC08_IN_REPLAY")
        .output()
        .expect("sh runs");
    let stdout = String::from_utf8_lossy(&replay.stdout);
    let stderr = String::from_utf8_lossy(&replay.stderr);
    assert!(
        replay.status.success(),
        "experiments/rec-08/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("rec08-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    for expected in [
        "cases=33/33",
        "taken_over=16",
        "escalated=11",
        "parallel_writes=0",
        "leaked=0",
        "real_child_checks=10/10",
        "determinism=ok",
    ] {
        assert!(
            last.contains(expected),
            "unexpected replay summary {last:?}: missing {expected}\n{stdout}"
        );
    }
    let tests_on_line = last
        .split_whitespace()
        .find_map(|word| word.strip_prefix("tests="))
        .unwrap_or_else(|| panic!("no tests= on: {last}"));
    let (passed, total) = tests_on_line.split_once('/').unwrap_or(("0", "1"));
    assert_eq!(passed, total, "the replay ran every test: {last}");
}

/// The Python model's answer for one signal, as a compact tuple string.
fn python_verdict(python: &str, signal_json: &str, now: &str) -> String {
    let script = "import json, sys; sys.path.insert(0, sys.argv[1]); import liveness as lv; \
                  s = json.loads(sys.argv[2]); v = lv.classify(s, sys.argv[3], lv.Policy()); \
                  secs = v['silence_seconds']; secs = int(secs) if secs is not None and \
                  float(secs).is_integer() else secs; \
                  print(json.dumps([v['state'], v['reason'], v['delivered'], \
                  v['error_signal'], v['ended_confirmed'], v['silence_reference'], secs]))";
    let output = Command::new(python)
        .arg("-B")
        .arg("-c")
        .arg(script)
        .arg(root().join("experiments/rec-08"))
        .arg(signal_json)
        .arg(now)
        .output()
        .expect("python3 runs");
    assert!(
        output.status.success(),
        "python model failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[test]
fn the_rust_classifier_agrees_with_the_python_model() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the REC-08 parity check");
        return;
    };
    let now = "2026-12-01T01:00:00Z";
    // (signal JSON fragment, now minutes offset, Rust signal built to match)
    let base = r#"{"schema":"harness.liveness.signal/v1","work_item":"rec08#demo","generation":1,"run":"run-1","started_at":"2026-12-01T00:00:00Z"}"#;
    let cases: Vec<(String, DateTime<Utc>, Signal)> = vec![
        (
            r#"{"pid_alive":false,"exit_confirmed":true,"exit_code":0,"checks_passed":true}"#.to_string(),
            moment(60),
            {
                let mut s = Signal::new("rec08#demo", 1);
                s.run = "run-1".into();
                s.started_at = Some(moment(0));
                s.pid_alive = Some(false);
                s.exit_confirmed = Some(true);
                s.exit_code = Some(0);
                s.checks_passed = Some(true);
                s
            },
        ),
        (
            r#"{"pid_alive":false,"exit_confirmed":true,"exit_code":0,"tool_calls":500}"#.to_string(),
            moment(60),
            {
                let mut s = Signal::new("rec08#demo", 1);
                s.run = "run-1".into();
                s.started_at = Some(moment(0));
                s.pid_alive = Some(false);
                s.exit_confirmed = Some(true);
                s.exit_code = Some(0);
                s.tool_calls = 500;
                s
            },
        ),
        (
            r#"{"pid_alive":false,"exit_confirmed":true,"exit_code":0,"delivered":true,"checks_passed":false}"#.to_string(),
            moment(60),
            {
                let mut s = Signal::new("rec08#demo", 1);
                s.run = "run-1".into();
                s.started_at = Some(moment(0));
                s.pid_alive = Some(false);
                s.exit_confirmed = Some(true);
                s.exit_code = Some(0);
                s.delivered = true;
                s.checks_passed = Some(false);
                s
            },
        ),
        (
            r#"{"pid_alive":false,"exit_confirmed":true,"exit_code":0,"result_is_error":true}"#.to_string(),
            moment(60),
            {
                let mut s = Signal::new("rec08#demo", 1);
                s.run = "run-1".into();
                s.started_at = Some(moment(0));
                s.pid_alive = Some(false);
                s.exit_confirmed = Some(true);
                s.exit_code = Some(0);
                s.result_is_error = Some(true);
                s
            },
        ),
        (
            r#"{"pid_alive":false,"exit_confirmed":true,"exit_code":2,"error_reported":true}"#.to_string(),
            moment(60),
            {
                let mut s = Signal::new("rec08#demo", 1);
                s.run = "run-1".into();
                s.started_at = Some(moment(0));
                s.pid_alive = Some(false);
                s.exit_confirmed = Some(true);
                s.exit_code = Some(2);
                s.error_reported = true;
                s
            },
        ),
        (
            r#"{"pid_alive":true,"error_reported":true,"last_progress_at":"2026-12-01T00:59:00Z"}"#.to_string(),
            moment(60),
            {
                let mut s = Signal::new("rec08#demo", 1);
                s.run = "run-1".into();
                s.started_at = Some(moment(0));
                s.pid_alive = Some(true);
                s.error_reported = true;
                s.last_progress_at = Some(DateTime::parse_from_rfc3339("2026-12-01T00:59:00Z").unwrap().with_timezone(&Utc));
                s
            },
        ),
        (
            r#"{"pid_alive":true,"started_at":"2026-12-01T00:00:00Z","last_progress_at":"2026-12-01T00:10:00Z"}"#.to_string(),
            moment(60),
            {
                let mut s = Signal::new("rec08#demo", 1);
                s.run = "run-1".into();
                s.started_at = Some(moment(0));
                s.pid_alive = Some(true);
                s.last_progress_at = Some(moment(10));
                s
            },
        ),
        (
            r#"{"pid_alive":true,"started_at":"2026-12-01T00:00:00Z","last_progress_at":"2026-12-01T00:50:00Z"}"#.to_string(),
            moment(60),
            {
                let mut s = Signal::new("rec08#demo", 1);
                s.run = "run-1".into();
                s.started_at = Some(moment(0));
                s.pid_alive = Some(true);
                s.last_progress_at = Some(moment(50));
                s
            },
        ),
        (
            r#"{"pid_alive":true,"started_at":"2026-12-01T00:00:00Z","lane_updated_at":"2026-12-01T00:50:00Z"}"#.to_string(),
            moment(60),
            {
                let mut s = Signal::new("rec08#demo", 1);
                s.run = "run-1".into();
                s.started_at = Some(moment(0));
                s.pid_alive = Some(true);
                s.lane_updated_at = Some(moment(50));
                s
            },
        ),
        (
            r#"{"pid_alive":true,"lane_standing":"interrupted"}"#.to_string(),
            moment(60),
            {
                let mut s = Signal::new("rec08#demo", 1);
                s.run = "run-1".into();
                s.started_at = Some(moment(0));
                s.pid_alive = Some(true);
                s.lane_standing = "interrupted".into();
                s
            },
        ),
        (
            r#"{"pid_alive":true,"started_at":"2026-12-01T00:00:00Z","lane_standing":"done"}"#.to_string(),
            moment(60),
            {
                let mut s = Signal::new("rec08#demo", 1);
                s.run = "run-1".into();
                s.started_at = Some(moment(0));
                s.pid_alive = Some(true);
                s.lane_standing = "done".into();
                s
            },
        ),
    ];

    for (fragment, when, signal) in cases {
        let fields = fragment.trim_start_matches('{');
        let json = format!("{},{}", &base[..base.len() - 1], fields);
        let now_text = when.format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let wanted: Vec<serde_json::Value> =
            serde_json::from_str(&python_verdict(&python, &json, &now_text)).expect("JSON answer");
        let rust = liveness::classify(&signal, when);
        let got = serde_json::json!([
            rust.state,
            rust.reason,
            rust.delivered,
            rust.error_signal,
            rust.ended_confirmed,
            rust.silence_reference,
            rust.silence_seconds,
        ]);
        assert_eq!(got, serde_json::Value::Array(wanted), "{fragment}");
    }
}

#[test]
fn redaction_agrees_between_rust_and_python() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the REC-08 redaction parity check");
        return;
    };
    let script = "import json, sys; sys.path.insert(0, sys.argv[1]); import liveness as lv; \
                  print(json.dumps([lv.redact(x) for x in sys.argv[2:]]))";
    let inputs = [
        "worker exited with code 3",
        "failed with sk-proj-abcdefgh12345678 here",
        "token=supersecretvalue123456",
        "Authorization: Bearer abcdef123456",
        "https://user:hunter2@example.com/repo",
        "ghp_abcdefgh12345678",
        "AKIAABCDEFGHIJKLMNOP leaked",
        "line one\nline two\tand more",
    ];
    let output = Command::new(&python)
        .arg("-B")
        .arg("-c")
        .arg(script)
        .arg(root().join("experiments/rec-08"))
        .args(inputs)
        .output()
        .expect("python3 runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let wanted: Vec<String> = serde_json::from_slice(&output.stdout).expect("a JSON list");
    for (raw, want) in inputs.iter().zip(wanted) {
        assert_eq!(liveness::redact(raw), want, "{raw}");
    }
}
