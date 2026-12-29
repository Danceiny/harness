//! CTX-01 and CTX-02: does what a seat is told make it decide as the owner would (`experiments/ctx-01/`, `ctx-02/`)?
//!
//! Asks no model. Holds the published records together: what each run read is what was frozen before it, the summaries
//! are what the recorded answers give, and so are the tables of CTX-01's page, which were counted again after the run.
//!
//! Standard library Python only; skipped with a message when no python3 is on PATH.

use std::path::Path;
use std::process::Command;

#[test]
fn inputs_are_as_frozen_and_the_numbers_are_what_the_answers_give() {
    let experiments = Path::new(env!("CARGO_MANIFEST_DIR")).join("../experiments");
    for (experiment, script, check) in [
        ("ctx-01", "freeze.py", "--check"),
        ("ctx-01", "score.py", "--check"),
        ("ctx-01", "recount.py", "--check"),
        ("ctx-02", "ctx02.py", "check"),
    ] {
        let Ok(output) = Command::new("python3")
            .args(["-B", script, check])
            .current_dir(experiments.join(experiment))
            .output()
        else {
            eprintln!("python3 not found on PATH: skipping the CTX checks");
            return;
        };
        assert!(
            output.status.success(),
            "experiments/{experiment}/{script} {check}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
