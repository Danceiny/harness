//! Read declarations as data. Never execute a build, expand a shell variable or fetch dependencies.
use super::*;

const FILES: [&str; 4] = ["Cargo.toml", "package.json", "go.mod", ".gitmodules"];
const FOLDERS: [&str; 6] = ["crates", "packages", "services", "apps", "modules", "libs"];
const COMPONENT_LIMIT: usize = 64;

#[derive(Default)]
struct Manifest {
    package: String,
    members: Vec<String>,
    dependencies: Vec<Dependency>,
}

#[derive(Default)]
struct Dependency {
    package: String,
    repo: Option<String>,
    path: Option<String>,
}

fn package(ecosystem: &str, name: &str) -> String {
    if relative(name.strip_prefix('@').unwrap_or(name)) {
        format!("pkg:{ecosystem}/{name}")
    } else {
        String::new()
    }
}

fn cargo(text: &str) -> Option<Manifest> {
    let value: toml::Value = toml::from_str(text).ok()?;
    let mut found = Manifest::default();
    if let Some(name) = value
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(toml::Value::as_str)
    {
        found.package = package("cargo", name);
    }
    if let Some(members) = value
        .get("workspace")
        .and_then(|w| w.get("members"))
        .and_then(toml::Value::as_array)
    {
        found.members.extend(
            members
                .iter()
                .filter_map(toml::Value::as_str)
                .map(str::to_owned),
        );
    }
    for root in std::iter::once(&value).chain(value.get("workspace")) {
        for kind in ["dependencies", "build-dependencies", "dev-dependencies"] {
            let Some(deps) = root.get(kind).and_then(toml::Value::as_table) else {
                continue;
            };
            for (name, spec) in deps {
                let field = |k: &str| spec.get(k).and_then(toml::Value::as_str);
                found.dependencies.push(Dependency {
                    package: package("cargo", field("package").unwrap_or(name)),
                    repo: field("git").and_then(remote),
                    path: field("path").map(str::to_owned),
                });
            }
        }
    }
    Some(found)
}

fn npm(text: &str) -> Option<Manifest> {
    let value: Value = serde_json::from_str(text).ok()?;
    let mut found = Manifest::default();
    if let Some(name) = value["name"].as_str() {
        found.package = package("npm", name);
    }
    let workspaces = &value["workspaces"];
    if let Some(members) = workspaces
        .as_array()
        .or_else(|| workspaces["packages"].as_array())
    {
        found
            .members
            .extend(members.iter().filter_map(Value::as_str).map(str::to_owned));
    }
    for kind in [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ] {
        let Some(deps) = value[kind].as_object() else {
            continue;
        };
        for (name, spec) in deps {
            let Some(spec) = spec.as_str() else { continue };
            let repo = if let Some(slug) = spec.strip_prefix("github:") {
                remote(&format!("https://github.com/{slug}"))
            } else if spec.starts_with("git+")
                || spec.starts_with("git@")
                || spec.starts_with("ssh:")
                || spec.split('#').next().is_some_and(|s| s.ends_with(".git"))
            {
                remote(spec)
            } else {
                None
            };
            let path = spec
                .strip_prefix("file:")
                .or_else(|| spec.strip_prefix("link:"))
                .map(str::to_owned);
            found.dependencies.push(Dependency {
                package: package("npm", name),
                repo,
                path,
            });
        }
    }
    Some(found)
}

fn go(text: &str) -> Manifest {
    let mut found = Manifest::default();
    let mut block = "";
    let mut declared = BTreeMap::new();
    let mut replacements = BTreeMap::new();
    for raw in text.lines() {
        let raw = raw.split("//").next().unwrap_or_default().trim();
        if raw == ")" {
            block = "";
            continue;
        }
        let mut parts = raw.split_whitespace();
        let op = if block.is_empty() {
            parts.next().unwrap_or_default()
        } else {
            block
        };
        let Some(name) = parts.next() else { continue };
        if name == "(" {
            block = op;
            continue;
        }
        if op == "module" {
            found.package = package("go", name);
        }
        if op == "require" {
            declared.insert(name, name);
        }
        if op == "replace" {
            if let Some((_, value)) = raw.split_once("=>") {
                if let Some(target) = value.split_whitespace().next() {
                    replacements.insert(name, target);
                }
            }
        }
    }
    for name in declared.keys() {
        let to = replacements.get(name).copied().unwrap_or(name);
        let path = to.starts_with('.').then(|| to.to_owned());
        let repo = if to.starts_with("github.com/") {
            remote(&format!(
                "https://{}",
                to.split('/').take(3).collect::<Vec<_>>().join("/")
            ))
        } else {
            None
        };
        found.dependencies.push(Dependency {
            package: package("go", name),
            repo,
            path,
        });
    }
    found
}

fn submodules(text: &str) -> Manifest {
    let mut found = Manifest::default();
    let mut path = "";
    let mut url = None;
    for line in text.lines().chain(["["]) {
        let line = line.trim();
        if line.starts_with('[') {
            if let Some(repo) = url.take() {
                if relative(path) {
                    found.dependencies.push(Dependency {
                        package: format!("submodule/{path}"),
                        repo: Some(repo),
                        path: None,
                    });
                }
            }
            path = "";
        } else if let Some((key, value)) = line.split_once('=') {
            match key.trim() {
                "path" => path = value.trim(),
                "url" => url = remote(value),
                _ => {}
            }
        }
    }
    found
}

fn parse(file: &str, text: &str) -> Option<Manifest> {
    match file {
        "Cargo.toml" => cargo(text),
        "package.json" => npm(text),
        "go.mod" => Some(go(text)),
        ".gitmodules" => Some(submodules(text)),
        _ => None,
    }
}

fn directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Only shared project layouts and explicit workspace members, never a recursive directory walk.
fn members(root: &Path, patterns: &[String]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for pattern in patterns.iter().take(COMPONENT_LIMIT) {
        let pattern = pattern.trim_start_matches("./").trim_end_matches('/');
        let wildcard = pattern.strip_suffix("/*");
        let base = wildcard.unwrap_or(pattern);
        if !relative(base) || out.len() >= COMPONENT_LIMIT {
            continue;
        }
        let path = root.join(base);
        if !directory(&path) || fs::canonicalize(&path).ok().as_ref() != Some(&path) {
            continue;
        }
        if wildcard.is_none() {
            out.insert(base.into());
            continue;
        }
        let Ok(entries) = fs::read_dir(path) else {
            continue;
        };
        for entry in entries.flatten().take(COMPONENT_LIMIT) {
            if out.len() >= COMPONENT_LIMIT {
                break;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if segment(&name) && !name.starts_with('.') && directory(&entry.path()) {
                out.insert(format!("{base}/{name}"));
            }
        }
    }
    out
}

type Packages = BTreeMap<String, BTreeSet<(String, String)>>;
fn record(packages: &mut Packages, declared: &str, owner: &str, component: &str) {
    if !declared.is_empty() {
        packages
            .entry(declared.into())
            .or_default()
            .insert((owner.into(), component.into()));
    }
}

fn dependencies(
    scan: &mut Scan,
    packages: &Packages,
    component: &str,
    evidence: &str,
    manifest: Manifest,
) {
    for dep in manifest.dependencies {
        if scan.facts.len() >= FACT_LIMIT {
            break;
        }
        if dep.package.is_empty() {
            continue;
        }
        // A name shared by two projects cannot disambiguate a consumer. Preserve the
        // package reference without giving either repository ownership of the work.
        let (target, observed) = if let Some(repo) = dep.repo {
            ((repo, String::new()), true)
        } else if let Some(path) = dep.path {
            let Some(target) = scan.target(&scan.root.join(component).join(path)) else {
                scan.fact(Fact {
                    component: component.into(),
                    kind: "depends".into(),
                    object: dep.package.clone(),
                    resource: dep.package,
                    evidence: evidence.into(),
                    detail: "unresolved path dependency".into(),
                    ..Fact::default()
                });
                continue;
            };
            (target, true)
        } else {
            let candidate = packages
                .get(&dep.package)
                .filter(|ids| ids.len() == 1)
                .and_then(|ids| ids.first());
            (
                candidate
                    .cloned()
                    .unwrap_or_else(|| (dep.package.clone(), String::new())),
                false,
            )
        };
        scan.fact(Fact {
            component: component.into(),
            kind: "depends".into(),
            object: target.0,
            target_component: target.1,
            resource: dep.package,
            evidence: evidence.into(),
            detail: if observed {
                "declared dependency"
            } else {
                "package reference"
            }
            .into(),
            confidence: if observed { "observed" } else { "inferred" }.into(),
            ..Fact::default()
        });
    }
}

pub(super) fn scan(scan: &mut Scan) {
    let mut packages = Packages::new();
    let mut work = Vec::new();
    let mut patterns = Vec::new();
    for file in FILES {
        let Some(text) = read(&scan.root.join(file), FILE_LIMIT) else {
            continue;
        };
        let Some(manifest) = parse(file, &text) else {
            continue;
        };
        record(&mut packages, &manifest.package, &scan.subject, "");
        patterns.extend(manifest.members.iter().cloned());
        patterns.extend(manifest.dependencies.iter().filter_map(|d| d.path.clone()));
        let evidence = format!("{file}@{}", util::digest(&text, 24));
        work.push((String::new(), evidence, manifest));
    }
    patterns.extend(FOLDERS.iter().map(|dir| format!("{dir}/*")));
    for component in members(&scan.root, &patterns) {
        let dir = scan.root.join(&component);
        let separate = dir.join(".harness/project.toml").is_file() || dir.join(".git").exists();
        let (owner, target) = if separate {
            let id = scan
                .lookup(&dir)
                .unwrap_or_else(|| identity(&Project::new(&dir)));
            scan.projects
                .insert(dir.clone(), OnceCell::from(id.clone()));
            (id, String::new())
        } else {
            (scan.subject.clone(), component.clone())
        };
        let mut basis = None;
        for file in FILES {
            let Some(text) = read(&dir.join(file), FILE_LIMIT) else {
                continue;
            };
            let Some(manifest) = parse(file, &text) else {
                continue;
            };
            let evidence = format!("{component}/{file}@{}", util::digest(&text, 24));
            record(&mut packages, &manifest.package, &owner, &target);
            basis = Some(evidence.clone());
            if !separate {
                work.push((component.clone(), evidence, manifest));
            }
        }
        if separate || basis.is_some() {
            scan.fact(Fact {
                kind: if separate { "related" } else { "owns" }.into(),
                object: owner,
                target_component: target,
                resource: component.clone(),
                detail: if separate {
                    "nested project"
                } else {
                    "project component"
                }
                .into(),
                confidence: "observed".into(),
                evidence: basis.unwrap_or_else(|| format!("{component}/project")),
                ..Fact::default()
            });
        }
    }
    // A direct path or remote needs no package-name lookup. For unresolved
    // references read only manifests in the relevant ecosystem and ask Git
    // about the owner only if its declared package name actually matches.
    let wanted: BTreeSet<_> = work
        .iter()
        .flat_map(|(_, _, m)| m.dependencies.iter())
        .filter(|d| d.repo.is_none() && d.path.is_none() && !d.package.is_empty())
        .map(|d| d.package.as_str())
        .collect();
    for (file, prefix) in [
        ("Cargo.toml", "pkg:cargo/"),
        ("package.json", "pkg:npm/"),
        ("go.mod", "pkg:go/"),
    ] {
        if !wanted.iter().any(|key| key.starts_with(prefix)) {
            continue;
        }
        for dir in scan.projects.keys().filter(|d| !d.starts_with(&scan.root)) {
            let Some(text) = read(&dir.join(file), FILE_LIMIT) else {
                continue;
            };
            let Some(manifest) = parse(file, &text) else {
                continue;
            };
            if wanted.contains(manifest.package.as_str()) {
                if let Some(id) = scan.lookup(dir) {
                    record(&mut packages, &manifest.package, &id, "");
                }
            }
        }
    }
    for (component, source, manifest) in work {
        dependencies(scan, &packages, &component, &source, manifest);
    }
}
