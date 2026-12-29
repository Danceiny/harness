//! One target directory. The crate lives in `rust/`, every script, test and document in this
//! repository runs `<root>/target/debug/harness`, and cargo reads `.cargo/config.toml` from the
//! current directory upwards rather than from the manifest. So without a config at the root,
//! `cargo … --manifest-path rust/Cargo.toml` run at the root built into `rust/target/` while the
//! gate kept running `<root>/target/debug/harness`: the build went one place, the run went
//! another, and the run quietly used whatever older binary was there. Nothing goes red for that —
//! which is what this test is for.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the checkout above rust/")
        .to_path_buf()
}

/// Where cargo would build, asked from `at`.
fn target_directory(at: &Path, root: &Path) -> PathBuf {
    let out = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .current_dir(at)
        .args([
            "metadata",
            "--no-deps",
            "--offline",
            "--format-version",
            "1",
            "--manifest-path",
        ])
        .arg(root.join("rust/Cargo.toml"))
        .output()
        .expect("cargo metadata runs");
    assert!(
        out.status.success(),
        "cargo metadata in {}: {}",
        at.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("cargo metadata is json");
    let dir = parsed["target_directory"]
        .as_str()
        .expect("a target_directory")
        .to_string();
    std::fs::canonicalize(&dir).unwrap_or_else(|_| PathBuf::from(dir))
}

#[test]
fn cargo_builds_into_the_one_place_the_scripts_read_from_every_directory() {
    let root = root();
    let want = std::fs::canonicalize(root.join("target")).unwrap_or_else(|_| root.join("target"));
    // The directories this repository tells people to work from: its own root, the crate, and one
    // more that is neither, because the answer must not depend on which it is.
    for at in ["", "rust", "experiments"] {
        let at = root.join(at);
        assert_eq!(
            target_directory(&at, &root),
            want,
            "cargo run in {} builds somewhere else; the gate would keep running {}",
            at.display(),
            root.join("target/debug/harness").display()
        );
    }
}

#[test]
fn the_gate_still_runs_the_binary_from_that_place() {
    // The invariant above only matters because of this line: if the gate ever runs the binary from
    // somewhere else, the directory the build goes to has to move with it.
    let makefile = std::fs::read_to_string(root().join("Makefile")).expect("a Makefile");
    assert!(
        makefile.contains("target/debug/harness"),
        "the Makefile no longer runs target/debug/harness; build_layout.rs is now checking the wrong place"
    );
}
