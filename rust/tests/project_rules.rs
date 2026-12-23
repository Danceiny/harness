//! Replay first intake, recovery, false-positive controls and a clean clone with real CLI processes.
#[cfg(unix)]
#[test]
fn shared_requirements_before_memory() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let result = std::process::Command::new("sh")
        .arg("tests/project-rules.sh")
        .current_dir(repo)
        .env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"))
        .output()
        .expect("run project rule replay");
    assert!(
        result.status.success(),
        "project rule replay failed:\n{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
