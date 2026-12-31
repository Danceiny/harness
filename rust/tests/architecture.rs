//! The architecture rules this repository ships as examples, and the one it holds itself to: each fails on its
//! violating sample and passes on its clean one.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;

fn rules(root: &Path, file: &str) -> Vec<toml::Value> {
    let parsed: toml::Value =
        toml::from_str(&std::fs::read_to_string(root.join(file)).unwrap()).unwrap();
    let items = parsed["dod"]["item"].as_array().unwrap();
    items
        .iter()
        .filter(|item| item.get("bad").is_some())
        .cloned()
        .collect()
}

#[test]
fn every_rule_catches_its_bad_sample_and_passes_its_good_one() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut found = rules(root, "examples/architecture/project.toml");
    assert_eq!(found.len(), 2);
    found.extend(rules(root, ".harness/project.toml"));
    assert_eq!(found.len(), 3);
    for rule in found {
        let text = |key: &str| rule[key].as_str().unwrap();
        let run = |path: &str| {
            let line = text("run").replace("{path}", path);
            let out = Command::new("sh")
                .arg("-c")
                .arg(line)
                .current_dir(root)
                .output()
                .unwrap();
            (
                out.status.code(),
                String::from_utf8_lossy(&out.stdout).into_owned(),
            )
        };
        let (code, said) = run(text("bad"));
        assert!(
            code == Some(1) && said.contains(text("bad")),
            "{}: names the file: {said}",
            text("id")
        );
        assert_eq!(
            run(text("good")),
            (Some(0), String::new()),
            "{}",
            text("id")
        );
        assert_eq!(
            run("no/such/place").0,
            Some(2),
            "a rule that reads nothing does not pass"
        );
        if root.join(text("path")).exists() {
            assert_eq!(run(text("path")).0, Some(0), "{} holds here", text("id"));
        }
    }
}
