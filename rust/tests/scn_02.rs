//! SCN-02 (#233): scenario rule packs (`experiments/scn-02/`).
//!
//! Runs `experiments/scn-02/tests/test_scn02.py` with the real binary built by cargo
//! (`CARGO_BIN_EXE_harness`), so the packs, the samples, the recommendation, the human-only apply
//! and the red lines are checked against the product, not a mock. Standard library Python only;
//! skipped with a message when no python3 is on PATH. Nothing here touches the network or the
//! real home.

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
fn the_scn02_pack_samples_and_red_lines_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the SCN-02 rule pack tests");
        return;
    };
    let root = root();
    let script = root.join("experiments/scn-02/tests/test_scn02.py");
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
        "experiments/scn-02/tests/test_scn02.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("scn02 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}\n{stderr}"));
    let counts = summary.trim_start_matches("scn02 tests: ").trim();
    let counts = counts.split_whitespace().next().unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert_eq!(passed, total, "not every SCN-02 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 9,
        "expected at least 9 SCN-02 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_every_pack_has_ask_and_allow_samples",
        "test_each_pack_alone_asks_and_allows_its_samples",
        "test_dev_and_read_only_samples_stay_allowed_with_all_packs",
        "test_list_and_init_recommend_without_enabling",
        "test_apply_needs_a_human_and_then_the_rules_ask",
        "test_red_line_actions_ask_and_cannot_be_granted",
        "test_red_line_request_needs_a_plan_and_a_named_target",
    ] {
        assert!(
            stdout.contains(name),
            "missing {name} in:\n{stdout}\n{stderr}"
        );
    }
    let counts = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("scn02 summary "))
        .unwrap_or_else(|| panic!("no counts line in:\n{stdout}"));
    assert!(counts.contains("packs=4"), "{counts}");
    assert!(counts.contains("false_blocks=0"), "{counts}");
}
