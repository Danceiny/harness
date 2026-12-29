//! The end-to-end smoke of the poteto-gaps CLI surface (`rust/tests/poteto_smoke.sh`), run by
//! `make verify` against the binary the gate just built: intake, decisions, the comment scan and
//! its reviewer-gated apply with a recorded outcome, formal init, and the RSI and LoopX commands.
//!
//! The script runs in a scratch home of its own (`HARNESS_HOME` and `HOME` both point into a
//! temporary directory), so nothing of the machine's harness state is read or written. It needs
//! `sh` and `git` only; no cargo build is started here (`HARNESS_BIN` names the binary).

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the checkout above rust/")
        .to_path_buf()
}

#[test]
fn the_poteto_cli_smoke_passes_against_the_built_binary() {
    let script = root().join("rust/tests/poteto_smoke.sh");
    assert!(script.is_file(), "{} is missing", script.display());
    let home = std::env::temp_dir().join(format!(
        "harness-poteto-smoke-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|at| at.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&home).unwrap();
    let output = Command::new("sh")
        .arg(&script)
        .current_dir(root())
        .env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"))
        .env("HOME", &home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HARNESS_SESSION", "")
        .env("HARNESS_DELEGATED", "")
        .env("HARNESS_DRIVEN", "")
        .env("HARNESS_HUMAN_CHANNEL", "")
        .env(
            "PATH",
            format!(
                "{}:{}",
                std::env::var("PATH").unwrap_or_default(),
                "/usr/bin:/bin"
            ),
        )
        .output()
        .expect("sh runs");
    let _ = std::fs::remove_dir_all(&home);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "rust/tests/poteto_smoke.sh failed:\n{stdout}\n{stderr}"
    );
    assert!(
        stdout.contains("poteto smoke ok (T-"),
        "the smoke's last line is missing:\n{stdout}\n{stderr}"
    );
}
