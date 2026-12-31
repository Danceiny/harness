//! A project opts into infrastructure by placing a manifest in `.harness/infra/`.
//! A pin (schema = 1, installed = "name", sha256 = "…") instead selects that
//! exact manifest from the engineer's infra directory. Only trusted manifests
//! carry commands. A catalog is a read-only query whose response is data.

use crate::testbed::{spec::Spec, stage::Plan};
use crate::util::{self, HarnessError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

const LIMIT: u64 = 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    name: String,
    version: String,
    provider: String,
    description: String,
    catalog: String,
    profiles: BTreeMap<String, Map<String, Value>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    schema: u32,
    installed: String,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    capabilities: Vec<Capability>,
    resources: Map<String, Value>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Capability {
    id: String,
    profile: String,
    description: String,
    inputs: BTreeMap<String, String>,
    outputs: Vec<String>,
    requires: Vec<String>,
}

fn identifier(name: &str) -> bool {
    let first = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    name.bytes().next().is_some_and(first)
        && name
            .bytes()
            .all(|c| first(c) || matches!(c, b'.' | b'-' | b'_'))
}

fn read(path: &Path) -> Result<Vec<u8>> {
    if !path.symlink_metadata()?.is_file() {
        crate::bail!("{} must be a regular file, not a link", path.display());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        crate::bail!("infra file exceeds {LIMIT} bytes");
    }
    Ok(bytes)
}

fn directory(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_dir() => Ok(true),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err.into()),
        _ => crate::bail!("{} must be a directory, not a link", path.display()),
    }
}

fn files(root: &Path) -> Result<Vec<PathBuf>> {
    let base = root.join(".harness");
    let dir = base.join("infra");
    if !directory(&base)? || !directory(&dir)? {
        return Ok(vec![]);
    }
    let mut paths = vec![];
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "toml") {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

/// Malformed configuration should surface a diagnostic at discovery, not be skipped.
pub fn configured(root: &Path) -> bool {
    files(root).map_or(true, |paths| !paths.is_empty())
}

fn parse<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    let text = std::str::from_utf8(bytes).map_err(|_| HarnessError::new("expected UTF-8 TOML"))?;
    toml::from_str(text).map_err(|e| HarnessError::new(e.message()))
}

fn load(path: &Path) -> Result<Manifest> {
    let bytes = read(path)?;
    let m: Manifest = if let Ok(pin) = parse::<Pin>(&bytes) {
        if pin.schema != 1 || !identifier(&pin.installed) {
            crate::bail!("invalid infrastructure pin");
        }
        let dir = crate::paths::home().join("infra");
        if !directory(&dir)? {
            crate::bail!("no installed infrastructure at {}", dir.display());
        }
        let bytes = read(&dir.join(format!("{}.toml", pin.installed)))?;
        let text =
            std::str::from_utf8(&bytes).map_err(|_| HarnessError::new("expected UTF-8 TOML"))?;
        if pin.sha256 != util::digest(text, 64) {
            crate::bail!(
                "installed infrastructure {} changed; check the pin",
                pin.installed
            );
        }
        let m: Manifest = parse(&bytes)?;
        if m.name != pin.installed {
            crate::bail!("installed manifest does not match {}", pin.installed);
        }
        m
    } else {
        parse(&bytes)?
    };
    if m.schema != 1 || !identifier(&m.name) || !identifier(&m.provider) || m.provider.contains('.')
    {
        crate::bail!("expected infra schema 1 and valid name and provider");
    }
    if m.version.split('.').count() != 3
        || m.version
            .split('.')
            .any(|p| p.parse::<u32>().is_err() || p.starts_with('+'))
    {
        crate::bail!("infra version must have three numeric components");
    }
    if m.catalog.trim().is_empty() || m.description.trim().is_empty() || m.profiles.is_empty() {
        crate::bail!("infra needs a catalog command, description and profiles");
    }
    for (name, profile) in &m.profiles {
        let keys = ["run", "env", "prepare", "claim", "act"];
        if !identifier(name)
            || profile.keys().any(|k| !keys.contains(&k.as_str()))
            || !profile
                .get("run")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty())
        {
            crate::bail!("invalid infra profile {name}: expected run, env and optionally prepare, claim, act");
        }
        let Some(env) = profile
            .get("env")
            .and_then(Value::as_object)
            .filter(|e| !e.is_empty())
        else {
            crate::bail!("profile {name} needs environment constraints");
        };
        Spec::parse(env)?;
        let plan = Plan::of(profile)?;
        if plan.prepare.iter().any(|(key, _)| !env.contains_key(key)) {
            crate::bail!("profile {name} prepares a key without an environment constraint");
        }
    }
    Ok(m)
}

fn catalog(root: &Path, manifest: &Manifest) -> Result<Catalog> {
    // Limit the output *before* buffering. The shell's file limit counts blocks
    // of 512 or 1024 bytes. Check the exact byte limit while reading as well.
    let temp = util::TempDir::new("infra-")?;
    let output = temp.path().join("catalog.json");
    let file = output
        .to_str()
        .ok_or_else(|| HarnessError::new("expected UTF-8 temp path"))?;
    let command = util::strings(&[
        "/bin/sh",
        "-c",
        r#"umask 077; ulimit -f 2048 && exec /bin/sh -c "$1" >"$2" 2>/dev/null"#,
        "infra",
        &manifest.catalog,
        file,
    ]);
    let result = util::capture_raw(&command, root, Duration::from_secs(30), &[]);
    if result.code != 0 {
        crate::bail!(
            "infra catalog failed (exit {}, 30s timeout, {LIMIT} byte limit)",
            result.code
        );
    }
    let data: Catalog = serde_json::from_slice(&read(&output)?)
        .map_err(|e| HarnessError::new(format!("invalid infra catalog: {e}")))?;
    let mut ids = BTreeSet::new();
    for cap in &data.capabilities {
        if !identifier(&cap.id) || !ids.insert(&cap.id) {
            crate::bail!("invalid or duplicate capability {}", cap.id);
        }
        if !manifest.profiles.contains_key(&cap.profile) {
            crate::bail!("{} references unknown profile {}", cap.id, cap.profile);
        }
        if cap.description.trim().is_empty()
            || cap
                .inputs
                .iter()
                .any(|(key, desc)| !identifier(key) || desc.trim().is_empty())
        {
            crate::bail!("{} has invalid input names or missing descriptions", cap.id);
        }
        for list in [&cap.requires, &cap.outputs] {
            let mut seen = BTreeSet::new();
            if list.iter().any(|key| !identifier(key) || !seen.insert(key)) {
                crate::bail!("{} needs valid, distinct fact names", cap.id);
            }
        }
    }
    Ok(data)
}

pub fn discover(root: &Path) -> Result<Value> {
    let mut manifests = BTreeMap::new();
    for path in files(root)? {
        let m = load(&path).map_err(|e| HarnessError::new(format!("{}: {e}", path.display())))?;
        let name = m.name.clone();
        if manifests.insert(name.clone(), m).is_some() {
            crate::bail!("multiple infra manifests for {name}; select one version");
        }
    }
    let mut result = Map::new();
    for (name, m) in manifests {
        let data = catalog(root, &m).map_err(|e| HarnessError::new(format!("{name}: {e}")))?;
        result.insert(
            name,
            json!({
                "name": m.name, "version": m.version, "provider": m.provider,
                "description": m.description, "profiles": m.profiles,
                "capabilities": data.capabilities, "resources": data.resources,
            }),
        );
    }
    Ok(Value::Object(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    const SOURCE: &str = r#"
schema = 1
name = "company"
version = "1.0.0"
description = "Local development"
provider = "pool"
catalog = "cat inventory.json"
[profiles.isolated]
env = { "data.workspace" = "present" }
prepare = { "data.workspace" = "present" }
run = "test -d workspace"
"#;

    fn fixture(root: &Path) -> PathBuf {
        let dir = root.join(".harness/infra");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("company.toml");
        fs::write(&path, SOURCE).unwrap();
        path
    }

    fn inventory() -> Value {
        json!({"capabilities":[{"id":"search.list","profile":"isolated",
            "description":"Inspect available items","inputs":{},"outputs":["ids"],"requires":[]}],
            "resources":{"tenants":["blue"]}})
    }

    #[test]
    fn configuration_is_passive_and_discovery_reads_current_resources() {
        let home = Home::new("infra-discovery");
        let root = home.dir.path();
        assert!(!configured(root));
        assert_eq!(discover(root).unwrap(), json!({}));
        fixture(root);
        assert!(configured(root));
        assert!(discover(root).is_err()); // missing catalog input
        let mut data = inventory();
        for tenant in ["blue", "green"] {
            data["resources"]["tenants"][0] = json!(tenant);
            fs::write(root.join("inventory.json"), data.to_string()).unwrap();
            let result = discover(root).unwrap();
            assert_eq!(result["company"]["resources"], data["resources"]);
            assert_eq!(result["company"]["capabilities"], data["capabilities"]);
            assert_eq!(
                result["company"]["profiles"]["isolated"]["run"],
                "test -d workspace"
            );
        }
    }

    #[test]
    fn oversized_valid_json_is_not_accepted_as_a_catalog() {
        let home = Home::new("infra-size");
        let root = home.dir.path();
        fixture(root);
        let mut data = inventory();
        data["resources"]["extra"] = json!("x".repeat(LIMIT as usize));
        fs::write(root.join("inventory.json"), data.to_string()).unwrap();
        assert!(discover(root).is_err());
    }

    #[test]
    fn no_commands_from_catalog_and_no_ambiguous_bindings() {
        let home = Home::new("infra-validation");
        let root = home.dir.path();
        let path = fixture(root);
        let mut extra = inventory();
        extra["capabilities"][0]["run"] = json!("exit 0");
        let mut alias = inventory();
        alias["capabilities"][0]["profile"] = json!("missing");
        let mut duplicate = inventory();
        duplicate["capabilities"]
            .as_array_mut()
            .unwrap()
            .push(inventory()["capabilities"][0].clone());
        let mut bad_id = inventory();
        bad_id["capabilities"][0]["id"] = json!("other:search.list");
        for invalid in [extra, alias, duplicate, bad_id] {
            fs::write(root.join("inventory.json"), invalid.to_string()).unwrap();
            assert!(discover(root).is_err());
        }
        fs::write(root.join("inventory.json"), inventory().to_string()).unwrap();
        for invalid in [
            SOURCE.replace("schema = 1", "schema = 2"),
            SOURCE.replace("isolated", "../escape"),
            SOURCE.replace("run =", "unrecognized ="),
            SOURCE.replace("company", "../../company"),
        ] {
            fs::write(&path, invalid).unwrap();
            assert!(discover(root).is_err());
        }
        fs::write(&path, SOURCE).unwrap();
        fs::write(
            path.with_file_name("second.toml"),
            SOURCE.replace("1.0.0", "2.0.0"),
        )
        .unwrap();
        assert!(discover(root)
            .unwrap_err()
            .message
            .contains("multiple infra manifests"));
    }

    #[test]
    fn installed_manifests_must_be_explicit_and_match_the_pin() {
        let home = Home::new("infra-pin");
        let root = home.dir.path();
        let dir = crate::paths::home().join("infra");
        assert!(dir.starts_with(root));
        fs::create_dir_all(&dir).unwrap();
        let source = dir.join("company.toml");
        fs::write(&source, SOURCE).unwrap();
        fs::write(root.join("inventory.json"), inventory().to_string()).unwrap();
        assert!(!configured(root));
        let path = fixture(root);
        let pin = format!(
            "schema=1\ninstalled='company'\nsha256='{}'\n",
            util::digest(SOURCE, 64)
        );
        fs::write(&path, &pin).unwrap();
        assert_eq!(discover(root).unwrap()["company"]["version"], "1.0.0");
        fs::write(&source, SOURCE.replace("1.0.0", "1.1.0")).unwrap();
        assert!(discover(root).unwrap_err().message.contains("changed"));
        fs::write(&path, pin.replace("company", "../company")).unwrap();
        assert!(discover(root).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_do_not_opt_in_another_directory() {
        use std::os::unix::fs::symlink;
        let home = Home::new("infra-links");
        let root = home.dir.path();
        let path = fixture(root);
        let external = root.join("outside");
        fs::create_dir(&external).unwrap();
        let copy = external.join("company.toml");
        fs::rename(&path, &copy).unwrap();
        symlink(&copy, &path).unwrap();
        assert!(discover(root).unwrap_err().message.contains("link"));
        fs::remove_file(&path).unwrap();
        let dir = path.parent().unwrap();
        fs::remove_dir(dir).unwrap();
        symlink(&external, dir).unwrap();
        assert!(discover(root).unwrap_err().message.contains("link"));
    }
}
