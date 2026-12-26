//! The Codex approval host installer (`integrations/codex/install.sh`) and its offline test
//! (`integrations/codex/install.test.sh`): a scratch HOME, a throwaway checkout and stub
//! node/npm/codex executables. Never touches the real home, the real `codex` CLI or the network.
//! Skipped with a message when `sh`, `git` or `tar` is not on PATH.

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the checkout above rust/")
        .to_path_buf()
}

fn on_path(program: &str) -> bool {
    Command::new(program)
        .arg("--version")
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

#[test]
fn the_codex_install_script_holds_in_a_scratch_home() {
    for program in ["sh", "git", "tar"] {
        if !on_path(program) {
            eprintln!("{program} not found on PATH: skipping the Codex installer tests");
            return;
        }
    }
    let script = root().join("integrations/codex/install.test.sh");
    let output = Command::new("sh")
        .arg(&script)
        .current_dir(root())
        // The caller's HARNESS_HOME must not leak into the scratch world (for example, when
        // `make verify` runs under `harness prove` with a temporary HARNESS_HOME).
        .env("HARNESS_HOME", std::env::temp_dir().join("codex-install-not-the-scratch-home"))
        .output()
        .expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "integrations/codex/install.test.sh failed:\n{stdout}\n{stderr}"
    );
    assert!(
        stdout.contains("install.test.sh: all checks passed"),
        "the installer test did not report its checks:\n{stdout}\n{stderr}"
    );
}
