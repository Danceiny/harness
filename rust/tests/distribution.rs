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
