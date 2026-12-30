//! Only registered roots are in scope. Never scan the user's filesystem or
//! implicitly adopt the directory from which uninstall happened to be run.
use crate::paths::Project;
use crate::util::{self, HarnessError, Result};
use crate::{bail, bootstrap, config, integrations, machine, projects};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

fn registered() -> Result<BTreeMap<PathBuf, BTreeSet<String>>> {
    let mut roots = BTreeMap::<PathBuf, BTreeSet<String>>::new();
    let dir = machine::engineers_dir();
    if dir.is_symlink() {
        bail!("refusing linked engineer directory {}", dir.display());
    }
    if !dir.try_exists()? {
        return Ok(roots);
    }
    for item in fs::read_dir(dir)? {
        let item = item?;
        if item.file_type()?.is_symlink() {
            bail!("refusing linked engineer {}", item.path().display());
        }
        if !item.file_type()?.is_dir() {
            continue;
        }
        let path = item.path().join(projects::REGISTRY);
        if path.is_symlink() {
            bail!("refusing linked registry {}", path.display());
        }
        let Some(value) = util::read_json(&path)? else {
            continue;
        };
        let entries = value
            .get("projects")
            .and_then(|v| v.as_array())
            .ok_or_else(|| {
                HarnessError::new(format!("invalid project registry {}", path.display()))
            })?;
        for entry in entries {
            let entry: projects::Entry = serde_json::from_value(entry.clone())
                .map_err(|e| HarnessError::new(format!("{}: {e}", path.display())))?;
            for root in entry.roots {
                roots
                    .entry(root.into())
                    .or_default()
                    .insert(entry.id.clone());
            }
        }
    }
    Ok(roots)
}

// The contract is editable, not a file we can discard by name alone. Rebuild
// the template using the same detector as init and require byte equality.
fn generated(project: &Project, text: &str, ids: &BTreeSet<String>) -> Result<bool> {
    let Ok(doc) = text.parse::<toml::Table>() else {
        return Ok(false);
    };
    let field = |table: &str, name: &str| doc.get(table)?.get(name)?.as_str();
    let (Some(id), Some(name), Some(verify)) = (
        field("project", "id"),
        field("project", "name"),
        field("gates", "verify"),
    ) else {
        return Ok(false);
    };
    if !ids.contains(id) {
        bail!("project identity changed at {}", project.root.display());
    }
    let found = bootstrap::find_environments(&project.root);
    let checks = bootstrap::initial_checks(&found, &bootstrap::missing_levels(&found));
    let (gate, reason) = bootstrap::detect_gate(&project.root);
    Ok(
        text == config::project_toml(id, name, &gate, &reason, &checks)
            || text
                == config::project_toml(
                    id,
                    name,
                    verify,
                    "Set by `harness init --verify`.",
                    &checks,
                ),
    )
}

fn check_path(path: &Path, root: &Path) -> Result<()> {
    for part in path.ancestors().take_while(|p| *p != root) {
        if part.is_symlink() {
            bail!("refusing linked project path {}", part.display());
        }
    }
    Ok(())
}

fn clean_root(root: &Path, ids: &BTreeSet<String>, dry: bool) -> Result<()> {
    if !root.is_absolute()
        || root.parent().is_none()
        || fs::canonicalize(root)? != root
        || root == util::realpath(&crate::paths::user_home())
        || root.starts_with(util::realpath(&machine::machine_home()))
    {
        bail!("unsafe project root {}", root.display());
    }
    let project = Project::new(root);
    for relative in [
        ".harness/project.toml",
        ".harness/.gitignore",
        ".harness/local/backups",
        "AGENTS.md",
        "CLAUDE.md",
        ".claude/settings.json",
        ".claude/settings.local.json",
        ".codex/hooks.json",
        ".qoder/rules/harness.md",
        ".grok/hooks/harness.json",
        ".codebuddy/settings.json",
    ] {
        check_path(&root.join(relative), root)?;
    }
    let path = project.config_path();
    let mut files = Vec::new();
    if path.try_exists()? {
        let text = fs::read_to_string(&path)?;
        if generated(&project, &text, ids)? {
            files.push((path, text));
            let ignore = project.dir().join(".gitignore");
            if ignore.try_exists()? {
                let text = fs::read_to_string(&ignore)?;
                if matches!(
                    text.as_str(),
                    "# Per-checkout runtime state is never committed.\nlocal/\n"
                        | "# Per-checkout runtime state is never committed.\nlocal/\ntasks/\n"
                ) {
                    files.push((ignore, text));
                }
            }
        } else {
            println!("Keep custom project contract {}", path.display());
        }
    }
    let mut managed = !files.is_empty();
    let mut seen = BTreeSet::new();
    for scope in ["project", "local"] {
        for tool in integrations::TOOLS
            .iter()
            .filter(|t| t.scopes.contains(&scope))
        {
            for action in integrations::actions(tool.name, scope, Some(&project)) {
                if !seen.insert(action.title()) || !action.removable()? {
                    continue;
                }
                if matches!(action, integrations::Action::Exclude(_)) {
                    let (code, file, _) =
                        util::git(root, &["rev-parse", "--git-path", "info/exclude"]);
                    if code != 0 {
                        bail!("cannot locate git exclude file at {}", root.display());
                    }
                    check_path(&root.join(file), root)?;
                }
                action.state()?; // Parse invalid hook files during preflight, before any edits.
                managed = true;
                let obstacle = action.obstacle();
                if !obstacle.is_empty() {
                    bail!("{}: {obstacle}", root.display());
                }
                println!("Remove {}", action.title());
                if !dry {
                    action.remove()?;
                    if action.removable()? {
                        bail!("could not remove {}", action.title());
                    }
                }
            }
        }
    }
    for (path, text) in files.into_iter().rev() {
        println!("Remove {}", path.display());
        if !dry {
            check_path(&path, root)?;
            if fs::read_to_string(&path)? != text {
                bail!("changed during uninstall: {}", path.display());
            }
            fs::remove_file(path)?;
        }
    }
    if !dry && managed {
        for dir in [
            project.local_dir().join("backups"),
            project.local_dir(),
            project.dir(),
        ] {
            if dir.is_dir() && fs::read_dir(&dir)?.next().is_none() {
                fs::remove_dir(dir)?;
            }
        }
    }
    Ok(())
}

pub(super) fn run(clean: bool, dry: bool) -> Result<()> {
    let roots = match registered() {
        Err(e) if !clean => {
            println!("Keep projects (cannot list all roots: {e})");
            return Ok(());
        }
        result => result?,
    };
    for (root, ids) in roots {
        if !clean {
            println!("Keep project {}", root.display());
        } else if root.try_exists()? {
            println!("Project {}", root.display());
            clean_root(&root, &ids, dry)
                .map_err(|e| HarnessError::new(format!("{}: {e}", root.display())))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn setup(home: &Home) -> PathBuf {
        let root = home.dir.path().join("repo");
        fs::create_dir_all(root.join(".harness")).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let found = bootstrap::find_environments(&root);
        let checks = bootstrap::initial_checks(&found, &bootstrap::missing_levels(&found));
        let (gate, reason) = bootstrap::detect_gate(&root);
        fs::write(
            root.join(".harness/project.toml"),
            config::project_toml("demo", "Demo", &gate, &reason, &checks),
        )
        .unwrap();
        fs::write(
            root.join(".harness/.gitignore"),
            "# Per-checkout runtime state is never committed.\nlocal/\n",
        )
        .unwrap();
        fs::create_dir_all(home.engineer()).unwrap();
        let registry = serde_json::json!({"schema": projects::SCHEMA,"projects":[{"id":"demo","roots":[root,root]}]});
        fs::write(
            home.engineer().join(projects::REGISTRY),
            registry.to_string(),
        )
        .unwrap();
        root
    }

    #[test]
    fn projects_are_explicit_previewable_and_repeatable() {
        let home = Home::new("uninstall-projects");
        let root = setup(&home);
        let path = root.join("AGENTS.md");
        let original = "Keep these notes.\n";
        fs::write(&path, original).unwrap();
        integrations::InstructionBlock::new(path.clone())
            .apply()
            .unwrap();
        let installed = fs::read_to_string(&path).unwrap();
        assert_ne!(installed, original);
        run(false, false).unwrap();
        run(true, true).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), installed);
        assert!(root.join(".harness/project.toml").is_file());
        run(true, false).unwrap();
        run(true, false).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), original);
        assert!(!root.join(".harness").exists());
    }

    #[test]
    fn preserve_custom_contract_and_reject_linked_targets() {
        let home = Home::new("uninstall-custom");
        let root = setup(&home);
        let path = root.join(".harness/project.toml");
        let text = fs::read_to_string(&path).unwrap() + "\n# team policy\n";
        fs::write(&path, &text).unwrap();
        run(true, false).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&path, root.join("AGENTS.md")).unwrap();
            assert!(run(true, true).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
    }
}
