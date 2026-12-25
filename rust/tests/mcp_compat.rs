//! The read MCP server's test dependency range and its refusal message
//! (`integrations/chatgpt/mcp_compat.py`, `test_mcp_version.py`, `requirements-test.txt`).
//!
//! Standard library Python only; skipped with a message when no python3 is on PATH. Nothing here
//! needs the MCP SDK, the network or the real home.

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
fn the_mcp_version_range_and_its_message_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the MCP version-range test");
        return;
    };
    let script = root().join("integrations/chatgpt/test_mcp_version.py");
    let output = Command::new(&python)
        .arg(&script)
        .current_dir(root())
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "integrations/chatgpt/test_mcp_version.py failed:\n{stdout}\n{stderr}"
    );
    assert!(
        stdout.contains("test_mcp_version.py: all checks passed"),
        "the version-range test did not report its checks:\n{stdout}\n{stderr}"
    );
}
