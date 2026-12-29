//! What an existing whole pass still covers after an isolated change.
use harness::config::Gates;

fn stale(path: &str) -> Vec<String> {
    let file: toml::Value = toml::from_str(include_str!("../../.harness/project.toml")).unwrap();
    let gates: Gates = file["gates"].clone().try_into().unwrap();
    let parts = gates.parts().unwrap();
    if !parts.iter().any(|part| part.covers(path))
        || parts
            .iter()
            .any(|part| part.covers(path) && part.run == gates.verify)
    {
        return vec![gates.verify];
    }
    parts
        .iter()
        .filter(|part| part.live || part.covers(path))
        .map(|part| part.id.clone())
        .collect()
}

#[test]
fn unknown_and_library_inputs_keep_the_full_gate() {
    for path in [
        "unknown",
        "rust/src/auth.rs",
        "rust/Cargo.lock",
        "scripts/rust-test.sh",
        "rust/tests/fixtures/comments/labelled.json",
        "rust/tests/golden/commands-v0.1.txt",
    ] {
        assert_eq!(stale(path), ["make verify"], "{path}");
    }
}

#[test]
fn keep_the_checks_that_read_each_kind_of_non_library_input() {
    assert_eq!(stale(".github/workflows/release.yml"), ["docs"]);
    assert_eq!(stale("rust/tests/support/mod.rs"), ["docs", "integration"]);
    assert_eq!(
        stale("rust/tests/golden/cases/auth-check.json"),
        ["docs", "corpus"]
    );
    assert_eq!(
        stale("rust/tests/golden/expected/leases.json"),
        ["docs", "corpus"]
    );
    for path in [
        "examples/plan-adapter/adapter.py",
        "experiments/plan-quality/calibration.json",
    ] {
        assert_eq!(stale(path), ["docs", "planning-tools"], "{path}");
    }
}
