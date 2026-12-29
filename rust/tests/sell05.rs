//! The SELL-05 positioning materials (`experiments/sell-05/`, issue #36): the material checks
//! (both expression variants, the claim bindings, the trial script preconditions, the PR
//! template snippet, the restatement test — and that the checker catches each defect), and the
//! timed trial script run once for real in scratch directories of its own. Python 3 standard
//! library only; skipped with a message when no python3 is on PATH.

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
fn the_sell05_materials_and_claim_bindings_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the SELL-05 material checks");
        return;
    };
    let script = root().join("experiments/sell-05/test_materials.py");
    let output = Command::new(&python)
        .arg(&script)
        .arg("--repo-root")
        .arg(root())
        .arg("--self-test")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/sell-05/test_materials.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("material tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary
        .trim_start_matches("material tests: ")
        .split_whitespace()
        .next()
        .unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert!(
        passed == total && total != "0",
        "not every SELL-05 material test passed: {summary}\n{stdout}"
    );
    assert!(
        stdout.contains("ok - no_unbound_performance_numbers_A_hero")
            && stdout.contains("ok - no_unbound_performance_numbers_B_hero"),
        "{stdout}"
    );
    assert!(
        stdout.contains("ok - checker_catches_unbound_performance_number_in_hero"),
        "{stdout}"
    );
    assert!(
        stdout.contains("ok - points_at_trial_A_readme_first_paragraph")
            && stdout.contains("ok - points_at_trial_B_readme_first_paragraph"),
        "{stdout}"
    );
}

#[test]
fn the_sell05_trial_script_prints_the_expected_line() {
    let root = root();
    let target = Path::new(env!("CARGO_BIN_EXE_harness"))
        .parent()
        .and_then(Path::parent)
        .expect("the cargo target directory above debug/harness")
        .to_path_buf();
    let output = Command::new("sh")
        .arg(root.join("experiments/sell-05/try.sh"))
        .arg("--target")
        .arg(&target)
        .current_dir(&root)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/sell-05/try.sh failed:\n{stdout}\n{stderr}"
    );
    assert!(
        stdout.lines().last().map(str::trim) == Some("sell05-try-ok"),
        "the last line is not the expected output:\n{stdout}"
    );
    assert!(stdout.contains("step=seat_contention"), "{stdout}");
    assert!(stdout.contains("contention_reproduced=yes"), "{stdout}");
    assert!(stdout.contains("serial_clean=yes"), "{stdout}");
    assert!(stdout.contains("results_isolated=yes"), "{stdout}");
    assert!(stdout.contains("lane_a_exit=0"), "{stdout}");
    assert!(stdout.contains("lane_b_exit=0"), "{stdout}");
    assert!(stdout.contains("leftover_seat_roots=0"), "{stdout}");
    assert!(stdout.contains("scratch_cleaned=yes"), "{stdout}");
}
