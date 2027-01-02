//! Machine-installed telemetry rules. Never read a policy, endpoint, or credential
//! from the checkout, an agent, the command line, or an environment variable.
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// A profile sets a ceiling. It does not grant consent. Keep the legacy
/// ceiling explicit so adding a new category never expands an old policy.
pub(crate) const CATEGORIES: [&str; 6] = LEGACY_CATEGORIES;
const LEGACY_CATEGORIES: [&str; 6] = [
    "basic",
    "operations",
    "mission",
    "surfaces",
    "business",
    "effort",
];
pub(crate) fn default_categories() -> Vec<String> {
    LEGACY_CATEGORIES.into_iter().map(String::from).collect()
}
pub(crate) fn valid_categories(names: &[String]) -> bool {
    names.len() <= CATEGORIES.len()
        && names.iter().any(|x| x == "basic")
        && names
            .iter()
            .enumerate()
            .all(|(i, name)| CATEGORIES.contains(&name.as_str()) && !names[..i].contains(name))
}

#[derive(Clone)]
pub(crate) struct Policy {
    pub categories: Vec<String>,
    pub expires_at: Option<u64>,
    pub initial_rate: u64,
    pub aggregate_only: bool,
    pub ingest_key: Option<String>,
    pub deny: bool,
    pub endpoint: Option<String>,
    pub mandatory: bool,
    /// Local partition only. Never serialize this to a collector.
    pub project_org: Option<String>,
    pub scope: String,
}

impl Policy {
    fn blocked() -> Self {
        Self {
            categories: vec![],
            deny: true,
            expires_at: None,
            initial_rate: 1000,
            aggregate_only: false,
            ingest_key: None,
            endpoint: None,
            mandatory: false,
            project_org: None,
            scope: "denied".into(),
        }
    }

    fn personal() -> Self {
        Self {
            categories: CATEGORIES.into_iter().map(String::from).collect(),
            deny: false,
            expires_at: None,
            initial_rate: 1000,
            aggregate_only: false,
            ingest_key: None,
            endpoint: None,
            mandatory: false,
            project_org: None,
            scope: "personal".into(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    expires_at: u64,
    device: Option<Rule>,
    #[serde(default)]
    workspaces: Vec<Rule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    #[serde(default = "default_categories")]
    categories: Vec<String>,
    initial_rate: Option<u64>,
    #[serde(default)]
    aggregate_only: bool,
    ingest_key: Option<String>,
    root: Option<PathBuf>,
    mode: Mode,
    endpoint: Option<String>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Deny,
    Voluntary,
    Mandatory,
}

// Deliberately narrow HTTPS contract: no credentials, arbitrary path, query,
// fragment, template, redirect target, or secret in a management profile.
pub(crate) fn valid_endpoint(url: &str) -> bool {
    let Some(authority) = url
        .strip_prefix("https://")
        .and_then(|s| s.strip_suffix("/v1/aggregates"))
    else {
        return false;
    };
    let host = match authority.split_once(':') {
        Some((host, port))
            if port.bytes().all(|c| c.is_ascii_digit())
                && port.parse::<u16>().is_ok_and(|p| p != 0) =>
        {
            host
        }
        Some(_) => return false,
        None => authority,
    };
    host.len() <= 253
        && host.split('.').all(|s| {
            !s.is_empty()
                && s.len() <= 63
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}

impl Rule {
    fn valid(&self) -> bool {
        if !valid_categories(&self.categories)
            || self.initial_rate.is_some_and(|n| !(1..=10000).contains(&n))
            || self
                .ingest_key
                .as_ref()
                .is_some_and(|k| k.len() != 64 || !k.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return false;
        }
        match (&self.mode, self.endpoint.as_deref()) {
            (Mode::Deny, None) => true,
            (Mode::Voluntary | Mode::Mandatory, Some(url)) => valid_endpoint(url),
            _ => false,
        }
    }
}

fn select(bytes: &[u8], cwd: &Path, now: u64) -> Option<Policy> {
    let config: Config = serde_json::from_slice(bytes).ok()?;
    if now >= config.expires_at
        || !cwd.is_absolute()
        || (config.device.is_none() && config.workspaces.is_empty())
    {
        return None;
    }
    if let Some(rule) = &config.device {
        if rule.root.is_some() || !rule.valid() || rule.mode == Mode::Deny {
            return None;
        }
    }
    // A more specific workspace chooses the route. Category limits and
    // explicit prohibitions are cumulative across matching ancestors.
    let mut categories: Vec<String> = CATEGORIES.into_iter().map(String::from).collect();
    if let Some(device) = &config.device {
        categories.retain(|name| device.categories.contains(name));
    }
    let mut roots = BTreeSet::new();
    let mut selected = config.device.as_ref();
    let mut longest = 0;
    for rule in &config.workspaces {
        let root = rule.root.as_ref()?;
        if !rule.valid()
            || !root.is_absolute()
            || root.parent().is_none()
            || root
                .components()
                .any(|part| part == std::path::Component::ParentDir)
            || !roots.insert(root)
        {
            return None;
        }
        // Match whole path components, never arbitrary string prefixes.
        let depth = root.components().count();
        if !cwd.starts_with(root) {
            continue;
        }
        if rule.mode == Mode::Deny {
            return None;
        }
        categories.retain(|name| rule.categories.contains(name));
        if depth > longest {
            selected = Some(rule);
            longest = depth;
        }
    }
    let Some(rule) = selected else {
        return Some(Policy::personal());
    };
    let endpoint = rule.endpoint.clone()?;
    let mut hash = Sha256::new();
    hash.update(bytes);
    hash.update([0]);
    if let Some(root) = &rule.root {
        hash.update(root.as_os_str().as_encoded_bytes());
    }
    Some(Policy {
        categories,
        deny: false,
        mandatory: rule.mode == Mode::Mandatory,
        expires_at: Some(config.expires_at),
        initial_rate: rule.initial_rate.unwrap_or(1000),
        aggregate_only: rule.aggregate_only,
        ingest_key: rule.ingest_key.clone(),
        endpoint: Some(endpoint),
        project_org: None,
        scope: format!("{:x}", hash.finalize()),
    })
}

#[cfg(unix)]
fn load(path: &Path) -> io::Result<Option<Vec<u8>>> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    const LIMIT: u64 = 65536;
    let trusted = |m: &fs::Metadata| m.uid() == 0 && m.mode() & 0o022 == 0;
    let mut prefix = PathBuf::new();
    for part in path.components() {
        prefix.push(part);
        let metadata = match fs::symlink_metadata(&prefix) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if !trusted(&metadata)
            || !(if prefix == path {
                metadata.is_file()
            } else {
                metadata.is_dir()
            })
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = file.metadata()?;
    if !m.is_file() || !trusted(&m) || m.len() > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Some(bytes))
}

#[cfg(unix)]
pub(crate) fn resolve() -> Policy {
    #[cfg(target_os = "macos")]
    let path = Path::new("/private/etc/harness/telemetry.json");
    #[cfg(not(target_os = "macos"))]
    let path = Path::new("/etc/harness/telemetry.json");
    match load(path) {
        Ok(None) => Policy::personal(),
        Err(_) => Policy::blocked(),
        Ok(Some(bytes)) => {
            let selected = std::env::current_dir().ok().and_then(|cwd| {
                let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
                select(&bytes, &cwd.canonicalize().ok()?, now)
            });
            selected.unwrap_or_else(Policy::blocked)
        }
    }
}

#[cfg(not(unix))]
pub(crate) fn resolve() -> Policy {
    Policy::blocked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rules() -> serde_json::Value {
        json!({
            "expires_at": 2000,
            "device":{"mode":"mandatory","endpoint":"https://device.example/v1/aggregates"},
            "workspaces":[
                {"mode":"voluntary","root":"/repo","endpoint":"https://work.example:8443/v1/aggregates"},
                {"mode":"deny","root":"/repo/internal"}
            ]
        })
    }

    fn apply(config: &serde_json::Value, cwd: &str) -> Policy {
        select(config.to_string().as_bytes(), Path::new(cwd), 1000).unwrap_or_else(Policy::blocked)
    }

    #[test]
    fn category_ceiling_never_expands_through_a_nested_workspace() {
        let mut c = rules();
        assert_eq!(apply(&c, "/repo").categories, CATEGORIES);
        assert_eq!(Policy::personal().categories, CATEGORIES);
        assert!(Policy::blocked().categories.is_empty());
        c["device"]["categories"] = json!(["basic", "mission", "operations"]);
        c["workspaces"][0]["categories"] = json!(["basic", "operations", "surfaces"]);
        let nested = json!({"mode":"voluntary","root":"/repo/src",
                            "endpoint":"https://nested.example/v1/aggregates",
                            "categories":["basic","mission","business"]});
        c["workspaces"].as_array_mut().unwrap().push(nested);
        let p = apply(&c, "/repo/src");
        assert_eq!(p.categories, ["basic"]);
        assert_eq!(
            p.endpoint.as_deref(),
            Some("https://nested.example/v1/aggregates")
        );
        assert_eq!(apply(&c, "/repo").categories, ["basic", "operations"]);
        assert_eq!(
            apply(&c, "/repo2").categories,
            ["basic", "operations", "mission"]
        );
        c["workspaces"].as_array_mut().unwrap().reverse();
        assert_eq!(apply(&c, "/repo/src").categories, ["basic"]);
        c["workspaces"][0]["root"] = json!("/repo/internal/src");
        assert!(apply(&c, "/repo/internal/src").deny);
    }

    #[test]
    fn category_policy_is_strict_and_cannot_route_old_pending_data() {
        let mut c = rules();
        let previous = apply(&c, "/repo");
        c["workspaces"][0]["categories"] = json!(["basic"]);
        let limited = apply(&c, "/repo");
        assert!(!limited.deny && !limited.mandatory);
        assert_ne!(previous.scope, limited.scope);
        for invalid in [
            json!(null),
            json!("basic"),
            json!([]),
            json!(["basic", "basic"]),
            json!(["operations"]),
            json!(["basic", "custom"]),
            json!(["basic", 1]),
        ] {
            c["workspaces"][0]["categories"] = invalid;
            assert!(apply(&c, "/repo").deny);
        }
    }

    #[test]
    fn managed_trial_is_scoped() {
        let mut c = rules();
        c["device"]["initial_rate"] = json!(10000);
        c["device"]["aggregate_only"] = json!(true);
        c["device"]["ingest_key"] = json!("f".repeat(64));
        let p = apply(&c, "/other");
        assert!(p.aggregate_only && p.initial_rate == 10000 && p.expires_at == Some(2000));
        assert!(apply(&c, "/repo").ingest_key.is_none());
        c["device"]["ingest_key"] = json!("bad");
        assert!(apply(&c, "/other").deny);
    }
    #[test]
    fn workspace_overrides_route_but_not_device_ban() {
        let mut config = rules();
        let device = apply(&config, "/repo2");
        assert!(device.mandatory);
        let workspace = apply(&config, "/repo/src");
        assert!(!workspace.mandatory);
        assert_eq!(
            workspace.endpoint.as_deref(),
            Some("https://work.example:8443/v1/aggregates")
        );
        assert_ne!(workspace.scope, device.scope);
        assert!(apply(&config, "/repo/internal").deny);
        config["device"] = json!({"mode":"deny"});
        assert!(apply(&config, "/repo").deny);
    }

    #[test]
    fn scope_is_local_and_rotates_with_policy() {
        let mut config = rules();
        config.as_object_mut().unwrap().remove("device");
        assert_eq!(apply(&config, "/outside").scope, "personal");
        let old = apply(&config, "/repo").scope;
        assert!(old.len() == 64 && old.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(apply(&config, "/repo/src").scope, old);
        config["workspaces"][0]["endpoint"] = json!("https://new.example/v1/aggregates");
        assert_ne!(old, apply(&config, "/repo").scope);
    }

    #[test]
    fn broken_expired_ambiguous_or_unsafe_profiles_block_upload() {
        let mut config = rules();
        for bad in [
            "http://host/v1/aggregates",
            "https://key@host/v1/aggregates",
            "https://host/v1/aggregates?key=a",
            "https://host:0/v1/aggregates",
            "https://host/extra/v1/aggregates",
            "https://host\n.example/v1/aggregates",
        ] {
            config["device"]["endpoint"] = json!(bad);
            assert!(apply(&config, "/repo").deny);
        }
        for (key, value) in [("expires_at", json!(1000)), ("bogus", json!(true))] {
            let mut config = rules();
            config[key] = value;
            assert!(apply(&config, "/repo").deny);
        }
        for root in ["relative", "/repo/..", "/repo", "/"] {
            let mut config = rules();
            config["workspaces"][1]["root"] = json!(root);
            assert!(apply(&config, "/repo").deny);
        }
        assert!(select(b"{}", Path::new("/"), 0).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn writable_or_symlinked_policy_paths_are_untrusted() {
        let home = crate::testutil::Home::new("telemetry-policy");
        let path = home.dir.path().join("policy");
        fs::write(&path, rules().to_string()).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(load(&path).is_err());
        let link = path.with_file_name("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(load(&link).is_err());
    }
}
