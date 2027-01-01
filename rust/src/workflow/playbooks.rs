//! Domain knowledge the planner can combine. Playbooks have no command fields,
//! provider bindings, or authority. Only the runtime can attest an observation.
use crate::{
    org_packs,
    paths::Project,
    util::{HarnessError, Result},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path};

type Catalogue = BTreeMap<String, Value>;

const BUILTINS: &[(&str, &str)] = &[
    (
        "ota",
        include_str!("../../data/workflow/playbooks/ota.toml"),
    ),
    ("im", include_str!("../../data/workflow/playbooks/im.toml")),
    (
        "feed",
        include_str!("../../data/workflow/playbooks/feed.toml"),
    ),
    (
        "enterprise",
        include_str!("../../data/workflow/playbooks/enterprise.toml"),
    ),
    (
        "embedded",
        include_str!("../../data/workflow/playbooks/embedded.toml"),
    ),
];

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Playbook {
    schema: u32,
    name: String,
    version: String,
    description: String,
    #[serde(default)]
    concepts: Vec<String>,
    invariants: Vec<String>,
    strategies: Vec<String>,
    failure_modes: Vec<String>,
    evidence: Vec<String>,
    #[serde(default)]
    examples: Vec<String>,
}

fn validate(book: &Playbook, source: &str, id: &str) -> Result<()> {
    let valid_id = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    if book.name != id
        || !id.starts_with(valid_id)
        || !id
            .chars()
            .all(|c| valid_id(c) || matches!(c, '-' | '_' | '.'))
    {
        crate::bail!("{source} playbook {id}: expected a matching lowercase name");
    }
    if book.schema != 1
        || book.version.split('.').count() != 3
        || !book
            .version
            .split('.')
            .all(|n| n.parse::<u32>().is_ok_and(|v| v.to_string() == n))
    {
        crate::bail!("{source} playbook {id}: expected schema 1 and version x.y.z");
    }
    for (field, lines) in [
        ("invariants", &book.invariants),
        ("strategies", &book.strategies),
        ("failure_modes", &book.failure_modes),
        ("evidence", &book.evidence),
        ("examples", &book.examples),
        ("concepts", &book.concepts),
    ] {
        if (lines.is_empty() && !matches!(field, "concepts" | "examples"))
            || lines.iter().any(|l| l.trim().is_empty())
        {
            crate::bail!("{source} playbook {id}: empty {field}");
        }
    }
    if book.description.trim().is_empty() {
        crate::bail!("{source} playbook {id}: empty description");
    }
    Ok(())
}

/// Submitted methods and installed TOML books have the same data-only grammar.
pub(crate) fn validate_book(book: &Value) -> Result<()> {
    let parsed: Playbook = serde_json::from_value(book.clone())
        .map_err(|e| HarnessError::new(format!("invalid playbook: {e}")))?;
    validate(&parsed, "submitted", &parsed.name)
}

fn register(books: &mut Catalogue, source: &str, id: &str, text: &str) -> Result<()> {
    let book: Playbook = toml::from_str(text)
        .map_err(|e| HarnessError::new(format!("{source} playbook {id}: {e}")))?;
    validate(&book, source, id)?;
    let data = serde_json::to_value(book).map_err(|e| HarnessError::new(e.to_string()))?;
    insert(books, source, id, data)
}

fn insert(books: &mut Catalogue, source: &str, id: &str, mut data: Value) -> Result<()> {
    if let Some(existing) = books.get(id) {
        crate::bail!(
            "ambiguous playbook {id} from {} and {source}",
            existing["source"]
        );
    }
    data["source"] = Value::from(source);
    books.insert(id.into(), data);
    Ok(())
}

// Check both levels under a project root. A repository can link .harness
// itself outside the checkout just as easily as it can link one file.
fn directory(dir: &Path) -> Result<bool> {
    match fs::symlink_metadata(dir) {
        Ok(info) if info.is_dir() => Ok(true),
        Ok(_) => crate::bail!(
            "expected a playbook directory without links: {}",
            dir.display()
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn load(books: &mut Catalogue, source: &str, dir: &Path) -> Result<()> {
    if !directory(dir)? {
        return Ok(());
    }
    for file in fs::read_dir(dir)? {
        let path = file?.path();
        if path.extension().and_then(|s| s.to_str()) != Some("toml") {
            continue;
        }
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_file() || meta.len() > 64 * 1024 {
            crate::bail!(
                "expected a regular playbook file up to 64 KiB: {}",
                path.display()
            );
        }
        let id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(|| HarnessError::new("invalid playbook filename"))?;
        register(books, source, id, &fs::read_to_string(&path)?)?;
    }
    Ok(())
}

/// No source overrides another. An enterprise can add its own supplement
/// under a distinct name and the planner can select both.
pub fn catalogue(root: &Path) -> Result<BTreeMap<String, Value>> {
    scoped_catalogue(root, true)
}

fn scoped_catalogue(root: &Path, personal: bool) -> Result<Catalogue> {
    let mut books = BTreeMap::new();
    for (id, text) in BUILTINS {
        register(&mut books, "builtin", id, text)?;
    }
    if personal {
        load(
            &mut books,
            "engineer",
            &crate::paths::home().join("playbooks"),
        )?;
    }
    let project = root.join(".harness");
    if directory(&project)? {
        load(&mut books, "project", &project.join("playbooks"))?;
    }
    Ok(books)
}

fn pack_text(path: &Path) -> Result<String> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > 64 * 1024 {
        crate::bail!(
            "expected a regular org pack file up to 64 KiB: {}",
            path.display()
        );
    }
    Ok(fs::read_to_string(path)?)
}

/// Only approved methods for this project's authenticated member reach the
/// planner. Bind their identity and version to the subject, never candidates,
/// credentials or permissions. A pinned Git pack contributes prose only.
pub(super) fn project_catalogue(project: &Project, subject: &mut Value) -> Result<Catalogue> {
    let context = crate::methods::project_context(project)?;
    let enabled = context["playbooks"]
        .as_object()
        .ok_or_else(|| HarnessError::new("invalid enabled playbooks"))?;
    let org = context["org"]
        .as_str()
        .ok_or_else(|| HarnessError::new("missing methods organization"))?;
    let snapshot = org_packs::workflow_snapshot(project)?;
    let mut books = scoped_catalogue(&project.root, org.is_empty() && snapshot.is_none())?;
    if let Some(pin) = &snapshot {
        // Old pinned projects need no methods binding, but may only combine
        // books after the project is explicitly bound to that organization.
        if org != pin.meta.org_id && (!org.is_empty() || !enabled.is_empty()) {
            crate::bail!("pinned org packs do not match the project's methods organization")
        }
    }
    subject["methods"] = json!({
        "org":org, "member":context["member"], "roles":context["roles"], "version":context["version"]
    });
    for (id, value) in enabled {
        let mut book = value.clone();
        let source = book
            .as_object_mut()
            .and_then(|b| b.remove("source"))
            .ok_or_else(|| HarnessError::new("missing enabled playbook source"))?;
        let source = source
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| HarnessError::new("invalid enabled playbook source"))?;
        validate_book(&book)?;
        if book["name"] != *id {
            crate::bail!("enabled playbook name does not match {id}");
        }
        insert(&mut books, source, id, book)?;
    }
    if let Some(snapshot) = snapshot {
        let meta = snapshot.meta;
        subject["packs"] = json!({
            "org":meta.org_id, "rev":meta.rev, "commit":meta.commit, "digest":meta.digest
        });
        for pack in snapshot.packs {
            let markdown = pack_text(&snapshot.dir.join(pack.body_path()))?;
            let mut bindings = BTreeMap::new();
            let dir = snapshot.dir.join(&pack.path).join("bindings");
            if directory(&dir)? {
                for file in fs::read_dir(dir)? {
                    let file = file?;
                    let name = file
                        .file_name()
                        .into_string()
                        .map_err(|_| HarnessError::new("invalid binding filename"))?;
                    bindings.insert(name, pack_text(&file.path())?);
                }
            }
            insert(
                &mut books,
                "org-pack",
                &pack.id,
                json!({
                    "name":pack.id, "version":meta.commit, "kind":pack.kind,
                    "scope":pack.scope, "extends":pack.extends,
                    "markdown":markdown, "bindings":bindings
                }),
            )?;
        }
    }
    Ok(books)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    const SAMPLE: &str = r#"
schema = 1
name = "transit"
version = "1.2.0"
description = "Fare validation"
invariants = ["A transfer within the fare window costs zero."]
strategies = ["Compare transfers on both sides of the cutoff."]
failure_modes = ["Clock skew can move the cutoff."]
evidence = ["Link the two taps to the same journey."]
"#;

    #[test]
    fn domains_compose_across_sources_and_cannot_shadow_one_another() {
        let home = Home::new("playbooks");
        let root = home.dir.path();
        let company = home.engineer().join("playbooks");
        let local = root.join(".harness/playbooks");
        fs::create_dir_all(&company).unwrap();
        fs::create_dir_all(&local).unwrap();
        fs::write(company.join("transit.toml"), SAMPLE).unwrap();
        let file = local.join("fare.toml");
        fs::write(&file, SAMPLE.replace("transit", "fare")).unwrap();
        let books = catalogue(root).unwrap();
        for id in ["ota", "im", "feed", "enterprise", "embedded"] {
            assert_eq!(books[id]["source"], "builtin");
            assert!(books[id]["evidence"].as_array().unwrap().len() >= 2);
        }
        assert_eq!(books["transit"]["source"], "engineer");
        assert_eq!(books["fare"]["source"], "project");
        fs::write(local.join("transit.toml"), SAMPLE).unwrap();
        assert!(catalogue(root).unwrap_err().message.contains("ambiguous"));
    }

    #[test]
    fn executable_fields_unknown_versions_and_empty_guidance_are_invalid() {
        let home = Home::new("invalid-playbook");
        let dir = home.dir.path().join(".harness/playbooks");
        fs::create_dir_all(&dir).unwrap();
        for bad in [
            format!("{SAMPLE}\nrun = 'anything'"),
            SAMPLE.replace("schema = 1", "schema = 2"),
            SAMPLE.replace("1.2.0", "1.2"),
            SAMPLE.replace("transit", "ota"),
            SAMPLE.replace("Clock skew can move the cutoff.", " "),
        ] {
            fs::write(dir.join("transit.toml"), bad).unwrap();
            assert!(catalogue(home.dir.path()).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_project_cannot_import_knowledge_through_a_link() {
        use std::os::unix::fs::symlink;
        let home = Home::new("linked-playbook");
        let root = home.dir.path();
        let outside = root.join("other");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("transit.toml"), SAMPLE).unwrap();
        let local = root.join(".harness/playbooks");
        fs::create_dir_all(&local).unwrap();
        symlink(outside.join("transit.toml"), local.join("transit.toml")).unwrap();
        assert!(catalogue(root).is_err());
        fs::remove_dir_all(&local).unwrap();
        symlink(outside, local).unwrap();
        assert!(catalogue(root).is_err());
    }
}
