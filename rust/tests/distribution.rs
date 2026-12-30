//! One release tag supplies the CLI, agent plugins and the Orca installer.
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

#[test]
fn distribution_matches_the_binary() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let read = |file: &str| fs::read_to_string(root.join(file)).unwrap();
    let version = env!("CARGO_PKG_VERSION");
    let bridge: toml::Value =
        toml::from_str(&read("rust/crates/harness-bridge/Cargo.toml")).unwrap();
    assert_eq!(bridge["package"]["version"].as_str(), Some(version));
    for file in [
        "orca-plugin.json",
        ".claude-plugin/plugin.json",
        "integrations/chatgpt/plugin.json",
    ] {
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
        read("apps/workbench/demo.json"),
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

/// GitHub cannot work out the previous release from the tags `release.yml` makes: run the shared
/// release step (`scripts/release-publish.sh`, which `release.yml`'s last step calls) against a
/// stand-in `gh` and see where the notes are told to start.
#[cfg(unix)]
#[test]
fn release_notes_start_at_the_previous_version() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let workflow = fs::read_to_string(root.join(".github/workflows/release.yml")).unwrap();
    let step = workflow.split("- name: The release\n").nth(1).unwrap();
    let run_lines: Vec<&str> = step
        .lines()
        .skip_while(|line| !line.trim_start().starts_with("run:"))
        .collect();
    let script: String = match run_lines.first().copied() {
        Some(line) if line.trim_end().ends_with('|') => run_lines[1..]
            .iter()
            .take_while(|line| line.is_empty() || line.starts_with("          "))
            .map(|line| format!("{}\n", line.trim_start()))
            .collect(),
        Some(line) => format!("{}\n", line.trim_start().trim_start_matches("run:")),
        None => String::new(),
    };
    assert_eq!(
        script.trim(),
        "sh scripts/release-publish.sh",
        "the workflow's last step calls the shared release script"
    );
    let shared = fs::read_to_string(root.join("scripts/release-publish.sh")).unwrap();
    assert!(
        shared.contains("--notes-file release-notes.md")
            && shared.contains("previous_tag_name")
            && shared.contains("--generate-notes"),
        "scripts/release-publish.sh holds the notes logic the workflow used to inline"
    );
    let run = |tag: &str, released: &str, range: &str| {
        let dir = harness::util::TempDir::new("release-notes-").unwrap();
        let stand_in = r#"
gh() {
    case "$2" in
        */generate-notes)
            echo "$@" >&2
            echo "https://github.com/owner/repo/compare/$RANGE" ;;
        create) echo "$@" ;;
        *) printf '%s' "$RELEASED" ;;
    esac
}
"#;
        fs::create_dir_all(dir.path().join("dist")).unwrap();
        fs::write(
            dir.path()
                .join("dist/harness-v0.2.10-aarch64-apple-darwin.tar.gz"),
            b"x",
        )
        .unwrap();
        fs::write(dir.path().join("dist/SHA256SUMS"), b"").unwrap();
        fs::copy(
            root.join("scripts/release-publish.sh"),
            dir.path().join("release-publish.sh"),
        )
        .unwrap();
        std::process::Command::new("bash")
            .current_dir(dir.path())
            .args(["-ec", &(stand_in.to_owned() + &shared)])
            .env("TAG", tag)
            .env("GH_REPO", "owner/repo")
            .env("RELEASED", released)
            .env("RANGE", range)
            .output()
            .unwrap()
    };
    let versions = "v0.3.0\nv0.2.6\nv0.2.9\nnightly\nv0.2.10\n";
    let good = run("v0.2.10", versions, "v0.2.9...v0.2.10");
    assert!(good.status.success(), "{good:?}");
    assert!(String::from_utf8_lossy(&good.stderr).contains("previous_tag_name=v0.2.9 "));
    assert!(String::from_utf8_lossy(&good.stdout).contains("--notes-file release-notes.md"));
    assert!(String::from_utf8_lossy(&good.stdout)
        .contains("harness-v0.2.10-aarch64-apple-darwin.tar.gz"));
    let wrong = run("v0.2.10", versions, "v0.2.6...v0.2.10");
    assert!(!wrong.status.success() && wrong.stdout.is_empty());
    let first = run("v0.1.0", "", "");
    assert!(first.status.success());
    assert!(String::from_utf8_lossy(&first.stdout).contains("--generate-notes"));
}
