//! One release tag supplies the CLI, agent plugins and the Orca installer.
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

#[test]
fn distribution_matches_the_binary() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let read = |file: &str| fs::read_to_string(root.join(file)).unwrap();
    let version = env!("CARGO_PKG_VERSION");
    for file in ["orca-plugin.json", ".claude-plugin/plugin.json"] {
        let manifest: serde_json::Value = serde_json::from_str(&read(file)).unwrap();
        assert_eq!(manifest["version"], version, "{file}");
    }
    assert_eq!(
        read("orca/src/version.ts").trim(),
        format!("export const revision = 'v{version}'")
    );
    let digest = format!("{:x}", Sha256::digest(read("install.sh").as_bytes()));
    assert!(read("orca/src/commands.ts").contains(&format!("const digest = '{digest}'")));
    assert!(!root.join("skills/harness").is_symlink());
    assert_eq!(
        read("skills/harness/SKILL.md"),
        read("rust/data/skill/SKILL.md")
    );
}

/// `make verify` has no Claude Code to run the panel with: hold what it reads to what the binary writes.
#[test]
fn the_panel_reads_the_schemas_the_binary_writes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let read = |file: &str| fs::read_to_string(root.join(file)).unwrap();
    let hooks: serde_json::Value = serde_json::from_str(&read("hooks/hooks.json")).unwrap();
    assert_eq!(
        hooks["modules"],
        serde_json::json!(["./register.tsx"]),
        "Claude Code loads one module"
    );
    let (panel, snapshot) = (read("hooks/register.tsx"), read("rust/src/snapshot.rs"));
    for schema in ["harness.board/v1", "harness.auth.requests/v1"] {
        assert!(panel.contains(schema), "the panel does not read {schema}");
        assert!(
            snapshot.contains(schema),
            "the binary does not write {schema}"
        );
    }
}

/// The desktop app is built apart from this workspace: hold what it reads to what the binary writes.
#[test]
fn the_desktop_app_reads_the_schemas_the_binary_writes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let read = |file: &str| fs::read_to_string(root.join(file)).unwrap();
    let (reader, demo) = (
        read("apps/desktop/src/harness.rs"),
        read("apps/desktop/ui/demo.json"),
    );
    let snapshot = read("rust/src/snapshot.rs");
    for schema in [
        "harness.board/v1",
        "harness.evidence/v1",
        "harness.handoff/v1",
    ] {
        assert!(reader.contains(schema), "the app does not read {schema}");
        assert!(demo.contains(schema), "the example has no {schema}");
        assert!(
            snapshot.contains(schema),
            "the binary does not write {schema}"
        );
    }
}

/// GitHub cannot work out the previous release from the tags `release.yml` makes: run its last step
/// against a stand-in `gh` and see where the notes are told to start.
#[cfg(unix)]
#[test]
fn release_notes_start_at_the_previous_version() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let workflow = fs::read_to_string(root.join(".github/workflows/release.yml")).unwrap();
    let step = workflow.split("- name: The release\n").nth(1).unwrap();
    let script: String = step
        .split("run: |\n")
        .nth(1)
        .unwrap()
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with("          "))
        .map(|line| format!("{}\n", line.trim_start()))
        .collect();
    let created = |tag: &str, released: &str| {
        // A shell function stands in for `gh`: it lists `released` and prints what `create` was given.
        let stand_in = format!(
            "gh() {{ if [ \"$1\" = api ]; then printf '%s' '{released}'; else echo \"$@\"; fi; }}\n"
        );
        let output = std::process::Command::new("bash")
            .args(["-ec", &(stand_in + &script)])
            .env("TAG", tag)
            .env("GH_REPO", "owner/repo")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    // Version order, not the order listed or the order of the letters; newer and odd tags are passed by.
    let notes = created("v0.2.10", "v0.3.0\nv0.2.6\nv0.2.9\nnightly\nv0.2.10\n");
    assert!(notes.contains("--notes-start-tag v0.2.9 "), "{notes}");
    let first = created("v0.1.0", "");
    assert!(
        first.contains("release create v0.1.0") && !first.contains("--notes-start-tag"),
        "{first}"
    );
}
