//! The SELL-06 local funnel replay (`experiments/sell-06/`, issue #37): the synthetic sample
//! report, duplicates, out-of-order events, missing fields, zero denominator, immature
//! observation windows, the two-channel drop-off comparison, the collection opt-out and the
//! data deletion flow. Python 3 standard library only; skipped with a message when no python3
//! is on PATH. Nothing here touches the network or the real home.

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
fn the_sell06_funnel_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the SELL-06 funnel tests");
        return;
    };
    let script = root().join("experiments/sell-06/test_funnel.py");
    let output = Command::new(&python)
        .arg(&script)
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/sell-06/test_funnel.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("funnel tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary
        .trim_start_matches("funnel tests: ")
        .split_whitespace()
        .next()
        .unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert!(
        passed == total && total != "0",
        "not every SELL-06 test passed: {summary}\n{stdout}"
    );
    for name in [
        "ok - test_sample_report_numbers",
        "ok - test_duplicate_events_dropped",
        "ok - test_out_of_order_events",
        "ok - test_missing_event_fields",
        "ok - test_zero_denominator",
        "ok - test_immature_observation_windows",
        "ok - test_opt_out_flow",
        "ok - test_delete_flow",
        "ok - test_two_channel_dropoff",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_sell06_replay_holds() {
    let script = root().join("experiments/sell-06/replay_sell06.sh");
    let out = std::env::temp_dir().join(format!(
        "harness-sell06-replay-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|at| at.as_nanos())
            .unwrap_or(0)
    ));
    let output = Command::new("sh")
        .arg(&script)
        .arg("--out")
        .arg(&out)
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .output()
        .expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let _ = std::fs::remove_dir_all(&out);
    assert!(
        output.status.success(),
        "experiments/sell-06/replay_sell06.sh failed:\n{stdout}\n{stderr}"
    );
    assert!(
        stdout.contains("sell06-replay-ok as_of=2026-12-21T12:00:00Z main=32/85=0.3765"),
        "replay summary missing:\n{stdout}"
    );
    assert!(
        stdout.contains("github=18/31=0.5806 unknown=2/6=0.3333"),
        "replay summary missing channel rates:\n{stdout}"
    );
}
