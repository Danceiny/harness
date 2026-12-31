//! What a person runs once, and what a repository may carry.
//!
//! Creating an engineer is [`crate::machine::create`]: one directory under the machine home with an
//! identity, a policy file to tune, and the directories that hold its memory and evidence. This
//! module keeps the rest of the Python `bootstrap`:
//!
//! * [`detect_gate`] reads the tree's own files — a Makefile, package.json, Cargo.toml, go.mod, a
//!   test configuration — for the one command that says it is good, as far as the files tell.
//! * [`init`] writes the repository contract `.harness/project.toml` for a team that wants to share
//!   one through git, and keeps per-checkout state out of git. It is optional: a repository without
//!   a contract is still worked in — what "verified" means there comes from the engineer's home or
//!   from [`detect_gate`] — so `init` is never a precondition for anything.
//! * [`describe_project`] and [`render_table`] summarise the contract for a person.
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use fancy_regex::Regex as FancyRegex;
use serde_json::{json, Map, Value};

use crate::bail;
use crate::config;
use crate::contract;
use crate::paths::{self, Project};
use crate::util::{self, HarnessError, Result};

// --- finding the project's own verification command ---------------------------------------------------------

/// `name: deps`, `a b: deps` and `name:: deps` are rules; `name := x`, `name ::= x` and
/// `name :::= x` are variables.
fn make_rule() -> &'static FancyRegex {
    static PATTERN: OnceLock<FancyRegex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        FancyRegex::new(
            r"(?m)^([A-Za-z0-9][A-Za-z0-9_./-]*(?:[ \t]+[A-Za-z0-9][A-Za-z0-9_./-]*)*)[ \t]*:{1,2}(?![:=])",
        )
        .expect("make rule pattern")
    })
}

fn make_targets(root: &Path) -> Vec<String> {
    for name in ["GNUmakefile", "makefile", "Makefile"] {
        let path = root.join(name);
        if path.is_file() {
            let Ok(text) = fs::read_to_string(&path) else {
                return Vec::new();
            };
            let mut targets = Vec::new();
            for found in make_rule().captures_iter(text.as_str()).flatten() {
                targets.extend(found[1].split_whitespace().map(|target| target.to_string()));
            }
            return targets;
        }
    }
    Vec::new()
}

fn node_command(root: &Path) -> (String, String) {
    let path = root.join("package.json");
    if !path.is_file() {
        return (String::new(), String::new());
    }
    let scripts = fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.get("scripts").cloned())
        .unwrap_or(Value::Null);
    let scripts = scripts.as_object().cloned().unwrap_or_default();
    let mut runner = "npm";
    for (lockfile, name) in [
        ("pnpm-lock.yaml", "pnpm"),
        ("yarn.lock", "yarn"),
        ("bun.lockb", "bun"),
        ("bun.lock", "bun"),
    ] {
        if root.join(lockfile).is_file() {
            runner = name;
            break;
        }
    }
    for script in ["verify", "check", "test"] {
        let body = match scripts.get(script) {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        };
        if !body.is_empty() && !body.contains("no test specified") {
            return (
                format!("{} run {}", runner, script),
                format!("the `{}` script in package.json", script),
            );
        }
    }
    (String::new(), String::new())
}

/// (command, why) — the one command that says this tree is good, as far as the files tell.
pub fn detect_gate(root: &Path) -> (String, String) {
    let targets = make_targets(root);
    for target in ["verify", "check", "test", "ci"] {
        if targets.iter().any(|found| found == target) {
            return (
                format!("make {}", target),
                format!("Detected: the `{}` target in the Makefile.", target),
            );
        }
    }
    let (command, why) = node_command(root);
    if !command.is_empty() {
        return (command, format!("Detected: {}.", why));
    }
    if root.join("Cargo.toml").is_file() {
        return (
            "cargo test".to_string(),
            "Detected: Cargo.toml.".to_string(),
        );
    }
    if root.join("go.mod").is_file() {
        return ("go test ./...".to_string(), "Detected: go.mod.".to_string());
    }
    if ["pytest.ini", "tox.ini", "conftest.py"]
        .iter()
        .any(|name| root.join(name).is_file())
    {
        return (
            "python3 -m pytest -q".to_string(),
            "Detected: pytest configuration.".to_string(),
        );
    }
    let pyproject = root.join("pyproject.toml");
    if pyproject.is_file() {
        let text = fs::read_to_string(&pyproject).unwrap_or_default();
        if text.contains("pytest") {
            return (
                "python3 -m pytest -q".to_string(),
                "Detected: pytest in pyproject.toml.".to_string(),
            );
        }
        if root.join("tests").is_dir() {
            return (
                "python3 -m unittest discover -s tests".to_string(),
                "Detected: pyproject.toml and a tests/ directory.".to_string(),
            );
        }
    }
    if root.join("pom.xml").is_file() {
        return ("mvn -q test".to_string(), "Detected: pom.xml.".to_string());
    }
    if root.join("gradlew").is_file() {
        return (
            "./gradlew test".to_string(),
            "Detected: the Gradle wrapper.".to_string(),
        );
    }
    if ["build.gradle", "build.gradle.kts"]
        .iter()
        .any(|name| root.join(name).is_file())
    {
        return (
            "gradle test".to_string(),
            "Detected: a Gradle build.".to_string(),
        );
    }
    (
        String::new(),
        "Nothing detected: set `verify` under `[gates]` in `.harness/project.toml`, or tasks close \
         without a verification run."
            .to_string(),
    )
}

// --- finding the environments a repository already describes -------------------------------------------------

/// One place this repository says a claim can be checked: a command for a test level, a CI pipeline, the
/// services a compose file starts, a browser-test configuration or a directory of fixtures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// `gate`, `unit`, `integration`, `api`, `e2e`, `ci`, `services` or `fixtures`.
    pub kind: &'static str,
    /// The command to run, or the path to read.
    pub what: String,
    /// Where it was read from, in words.
    pub source: String,
}

/// The four rungs of the testing ladder, lowest first.
pub const LEVELS: [&str; 4] = config::TEST_LEVELS;

/// The test level a script or target name claims, by its words: `test:integration` → integration,
/// `e2e-smoke` → e2e, `lint` → none. A name is a claim, not a proof.
fn level_of(name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let has = |known: &[&str]| words.iter().any(|word| known.contains(word));
    if lower.contains("end-to-end") || lower.contains("endtoend") {
        return Some("e2e");
    }
    if has(&[
        "e2e",
        "acceptance",
        "smoke",
        "ui",
        "browser",
        "playwright",
        "cypress",
    ]) {
        return Some("e2e");
    }
    if has(&["api", "contract", "contracts", "http"]) {
        return Some("api");
    }
    if has(&["integration", "integ", "int", "it", "db"])
        && has(&["test", "tests", "integration", "integ"])
    {
        return Some("integration");
    }
    if has(&["integration"]) {
        return Some("integration");
    }
    if has(&["test", "tests", "unit", "spec"]) {
        return Some("unit");
    }
    None
}

fn package_scripts(root: &Path) -> (String, Vec<String>) {
    let path = root.join("package.json");
    let scripts = fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.get("scripts").cloned())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    let mut runner = "npm";
    for (lockfile, name) in [
        ("pnpm-lock.yaml", "pnpm"),
        ("yarn.lock", "yarn"),
        ("bun.lockb", "bun"),
        ("bun.lock", "bun"),
    ] {
        if root.join(lockfile).is_file() {
            runner = name;
            break;
        }
    }
    let names = scripts
        .iter()
        .filter(|(_, body)| {
            !body
                .as_str()
                .unwrap_or_default()
                .contains("no test specified")
        })
        .map(|(name, _)| name.clone())
        .collect();
    (runner.to_string(), names)
}

/// The top-level service names of a compose file, read by indentation: enough to say what it starts.
fn compose_services(text: &str) -> Vec<String> {
    let mut services = Vec::new();
    let mut inside = false;
    let mut indent = None;
    for line in text.lines() {
        let trimmed = line.trim_end();
        if trimmed.trim_start().is_empty() || trimmed.trim_start().starts_with('#') {
            continue;
        }
        let depth = trimmed.len() - trimmed.trim_start().len();
        if depth == 0 {
            inside = trimmed == "services:";
            indent = None;
            continue;
        }
        if !inside {
            continue;
        }
        let depth_here = *indent.get_or_insert(depth);
        if depth == depth_here {
            if let Some(name) = trimmed.trim_start().strip_suffix(':') {
                if !name.is_empty() && !name.contains(' ') {
                    services.push(name.trim_matches(['"', '\'']).to_string());
                }
            }
        }
    }
    services
}

/// Directories of fixtures, golden files or recorded contracts, up to three levels down.
fn fixture_dirs(root: &Path) -> Vec<String> {
    const NAMES: [&str; 6] = [
        "testdata",
        "fixtures",
        "__fixtures__",
        "golden",
        "pacts",
        "cassettes",
    ];
    const SKIP: [&str; 7] = [
        ".git",
        "node_modules",
        "target",
        "vendor",
        "dist",
        "build",
        ".harness",
    ];
    fn walk(root: &Path, dir: &Path, depth: usize, found: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if !path.is_dir() || SKIP.contains(&name.as_str()) {
                continue;
            }
            if NAMES.contains(&name.as_str()) {
                let relative = path.strip_prefix(root).unwrap_or(&path);
                found.push(format!("{}/", relative.to_string_lossy()));
            } else if depth < 3 {
                walk(root, &path, depth + 1, found);
            }
        }
    }
    let mut found = Vec::new();
    walk(root, root, 1, &mut found);
    found
}

/// Where this repository already says claims can be checked, as far as its files tell. Nothing is run and
/// nothing is reached: each entry is what a file claims, for an engineer to confirm before citing it.
pub fn find_environments(root: &Path) -> Vec<Found> {
    let mut found = Vec::new();
    let (gate, why) = detect_gate(root);
    if !gate.is_empty() {
        found.push(Found {
            kind: "gate",
            what: gate.clone(),
            source: why
                .trim_start_matches("Detected: ")
                .trim_end_matches('.')
                .to_string(),
        });
    }
    let mut seen = std::collections::HashSet::new();
    seen.insert(gate);
    for target in make_targets(root) {
        let command = format!("make {}", target);
        if let Some(level) = level_of(&target) {
            if seen.insert(command.clone()) {
                found.push(Found {
                    kind: level,
                    what: command,
                    source: format!("the `{}` target in the Makefile", target),
                });
            }
        }
    }
    let (runner, scripts) = package_scripts(root);
    for script in scripts {
        let command = format!("{} run {}", runner, script);
        if let Some(level) = level_of(&script) {
            if seen.insert(command.clone()) {
                found.push(Found {
                    kind: level,
                    what: command,
                    source: format!("the `{}` script in package.json", script),
                });
            }
        }
    }
    let browser = [
        ("playwright.config", "a Playwright configuration"),
        ("cypress.config", "a Cypress configuration"),
        ("wdio.conf", "a WebdriverIO configuration"),
    ];
    for (stem, what) in browser {
        for extension in ["ts", "js", "mjs", "cjs"] {
            let name = format!("{}.{}", stem, extension);
            if root.join(&name).is_file() {
                found.push(Found {
                    kind: "e2e",
                    what: name,
                    source: what.to_string(),
                });
            }
        }
    }
    if root.join("cypress.json").is_file() {
        found.push(Found {
            kind: "e2e",
            what: "cypress.json".to_string(),
            source: "a Cypress configuration".to_string(),
        });
    }
    let manifests = [
        "go.mod",
        "package.json",
        "pom.xml",
        "build.gradle",
        "build.gradle.kts",
        "Cargo.toml",
        "pyproject.toml",
        "requirements.txt",
        "requirements-dev.txt",
    ];
    for name in manifests {
        let text = fs::read_to_string(root.join(name)).unwrap_or_default();
        if text.to_lowercase().contains("testcontainers") {
            found.push(Found {
                kind: "integration",
                what: name.to_string(),
                source: "depends on Testcontainers: tests start real dependencies in containers"
                    .to_string(),
            });
        }
    }
    let mut pipelines: Vec<String> = Vec::new();
    if let Ok(entries) = fs::read_dir(root.join(".github/workflows")) {
        let mut names: Vec<String> = entries
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".yml") || name.ends_with(".yaml"))
            .collect();
        names.sort();
        pipelines.extend(
            names
                .into_iter()
                .map(|name| format!(".github/workflows/{}", name)),
        );
    }
    for name in [
        ".gitlab-ci.yml",
        ".circleci/config.yml",
        "azure-pipelines.yml",
        ".buildkite/pipeline.yml",
        "Jenkinsfile",
        ".drone.yml",
    ] {
        if root.join(name).is_file() {
            pipelines.push(name.to_string());
        }
    }
    for pipeline in pipelines {
        let text = fs::read_to_string(root.join(&pipeline)).unwrap_or_default();
        let source = if text
            .lines()
            .any(|line| line.trim_start().starts_with("services:"))
        {
            "a CI pipeline that starts service containers: the one environment that is run on every change"
        } else {
            "a CI pipeline: the one environment that is run on every change"
        };
        found.push(Found {
            kind: "ci",
            what: pipeline,
            source: source.to_string(),
        });
    }
    let mut composes: Vec<String> = Vec::new();
    if let Ok(entries) = fs::read_dir(root) {
        let mut names: Vec<String> = entries
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| {
                (name.starts_with("docker-compose") || name.starts_with("compose"))
                    && (name.ends_with(".yml") || name.ends_with(".yaml"))
            })
            .collect();
        names.sort();
        composes.extend(names);
    }
    for compose in composes {
        let services =
            compose_services(&fs::read_to_string(root.join(&compose)).unwrap_or_default());
        let source = if services.is_empty() {
            "a compose file".to_string()
        } else {
            format!("a compose file that starts {}", services.join(", "))
        };
        found.push(Found {
            kind: "services",
            what: compose,
            source,
        });
    }
    for dir in fixture_dirs(root) {
        found.push(Found {
            kind: "fixtures",
            what: dir,
            source: "fixtures, golden files or recorded contracts".to_string(),
        });
    }
    found
}

/// The rungs nothing in the repository names. A gate that is itself a test command is the unit level.
pub(crate) fn missing_levels(found: &[Found]) -> Vec<&'static str> {
    let named = |level: &str| {
        found.iter().any(|entry| {
            entry.kind == level || (entry.kind == "gate" && level_of(&entry.what) == Some(level))
        })
    };
    LEVELS.into_iter().filter(|level| !named(level)).collect()
}

/// The command a finding stands for: its own, or what usually runs a browser-test configuration. Empty when only
/// a person knows it.
fn command_of(entry: &Found) -> String {
    match entry.what.split('.').next().unwrap_or("") {
        "playwright" => "npx playwright test".to_string(),
        "cypress" => "npx cypress run".to_string(),
        "wdio" => format!("npx wdio run {}", entry.what),
        _ if entry.source.contains("Testcontainers") => String::new(),
        _ => entry.what.clone(),
    }
}

/// The levels as `[[dod.item]]` drafts, one each, commented out: a script that was found may need a database that is
/// not here, and a check that is red on the first day gets removed. Empty when there is nothing to draft.
fn draft_checks(found: &[Found]) -> String {
    let mut out = Vec::new();
    for level in LEVELS {
        let mut entries: Vec<&Found> = found.iter().filter(|entry| entry.kind == level).collect();
        entries.sort_by_key(|entry| {
            (
                command_of(entry).is_empty(),
                entry.what != command_of(entry),
            )
        });
        let Some((first, others)) = entries.split_first() else {
            continue;
        };
        let command = command_of(first);
        out.push(format!("# Found: {} ({}).", first.what, first.source));
        for other in others {
            out.push(format!("# Also: {} ({}).", other.what, other.source));
        }
        let text = |text: &str| toml::Value::String(text.to_string()).to_string();
        out.push("# [[dod.item]]".to_string());
        out.push(format!("# id = \"{level}\""));
        out.push(format!("# level = \"{level}\""));
        out.push(format!(
            "# run = {}",
            text(if command.is_empty() {
                "<the command that runs them>"
            } else {
                &command
            })
        ));
        out.push("# when = [\"<the paths it protects>/**\"]".to_string());
        out.push(String::new());
    }
    if out.is_empty() {
        return String::new();
    }
    out.insert(
        0,
        "# Drafts from the names of scripts: run one, then remove the # to require it.".to_string(),
    );
    out.push("# Where a mistake costs most, ask for a level: a change there is not done on unit tests alone.".to_string());
    out.push(
        "# [risk.high]\n# path = [\"<such paths>/**\"]\n# level = \"integration\"".to_string(),
    );
    out.join("\n")
}

/// Reuse the exact generated comments when distinguishing a stock contract from local edits.
pub(crate) fn initial_checks(found: &[Found], missing: &[&str]) -> String {
    let mut checks = draft_checks(found);
    if !missing.is_empty() {
        let example = if checks.is_empty() {
            config::EXAMPLE_CHECK
        } else {
            ""
        };
        checks = format!(
            "{checks}{example}\n# No script or configuration names these test levels: {}.",
            missing.join(", ")
        );
    }
    checks
}

/// [`find_environments`] for a person: what was found, which rungs of the ladder nothing names, and where
/// the method is.
pub fn render_environments(found: &[Found]) -> String {
    let mut lines = vec![
        "Where this repository says claims can be checked (read from its files; nothing was run):"
            .to_string(),
    ];
    if found.is_empty() {
        lines.push("  nothing found".to_string());
    }
    let width = found
        .iter()
        .map(|entry| entry.what.chars().count())
        .max()
        .unwrap_or(0)
        .min(40);
    for entry in found {
        lines.push(format!(
            "  {:<12} {:<width$}  {}",
            entry.kind,
            entry.what,
            entry.source,
            width = width
        ));
    }
    let missing = missing_levels(found);
    if !missing.is_empty() {
        lines.push(format!("Nothing here names: {}.", missing.join(", ")));
    }
    let drafts = draft_checks(found);
    if !drafts.is_empty() {
        lines.push(format!("For `.harness/project.toml`:\n\n{drafts}\n"));
    }
    lines.push(
        "A name is a claim: run each with `harness prove` and see what it reaches before citing it. Method: \
         `harness playbook verifiable-environment`."
            .to_string(),
    );
    lines.join("\n")
}

// --- the repository contract -------------------------------------------------------------------------------

/// Write the repository contract `.harness/project.toml`. Returns what was done, as lines for the person.
///
/// Optional on purpose: this is for a team that wants to share what "verified" and "done" mean
/// through git. It refuses the machine home (the project files would land among the roster and the
/// engineers), refuses to overwrite an existing contract without `--force`, and keeps per-checkout
/// state out of git. The engineer takes the contract as written the moment it is written; loosening
/// it later is the human's call ([`contract::review`] runs here, and a weakening files a request).
pub fn init(
    root: &Path,
    verify: &str,
    name: &str,
    project_id: &str,
    local_state: bool,
    force: bool,
) -> Result<Vec<String>> {
    let project = Project::new(root);
    let mut done = Vec::new();
    if paths::holds_machine_home(&project.root) {
        bail!(
            "{} is the machine home (the roster and the engineers), not a project: cd into a \
             repository and run `harness init` there",
            project.dir().display()
        );
    }
    if project.config_path().is_file() && !force {
        bail!(
            "{} already exists (edit it, or pass --force to rewrite it)",
            project.relative(&project.config_path())
        );
    }
    let (command, reason) = if verify.is_empty() {
        detect_gate(&project.root)
    } else {
        (
            verify.to_string(),
            "Set by `harness init --verify`.".to_string(),
        )
    };
    let identifier = if project_id.is_empty() {
        paths::derive_project_id(&project.root)
    } else {
        util::slugify(project_id, 60)
    };
    let display = if name.is_empty() {
        util::realpath(&project.root)
            .file_name()
            .map(|found| found.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        name.to_string()
    };
    let found = find_environments(&project.root);
    let missing = missing_levels(&found);
    let checks = initial_checks(&found, &missing);
    util::atomic_write(
        &project.config_path(),
        &config::project_toml(&identifier, &display, &command, &reason, &checks),
        util::DEFAULT_MODE,
    )?;
    done.push(format!(
        "wrote {}",
        project.relative(&project.config_path())
    ));
    done.push(format!(
        "verification gate: {}",
        if command.is_empty() {
            reason
        } else {
            format!("`{}` — {}", command, reason)
        }
    ));

    let drafted: Vec<&str> = LEVELS
        .into_iter()
        .filter(|level| found.iter().any(|entry| entry.kind == *level))
        .collect();
    if !drafted.is_empty() {
        let unnamed = if missing.is_empty() {
            String::new()
        } else {
            format!("; nothing here names {}", missing.join(", "))
        };
        done.push(format!(
            "test levels drafted as comments, for you to check: {}{unnamed}",
            drafted.join(", ")
        ));
    }

    if let Some(file) = crate::boundaries::ownership_file(&project.root) {
        done.push(format!(
            "owners: {file} can be drafted into areas with `harness bootstrap --boundaries`"
        ));
    }
    for tool in crate::boundaries::tools(&project.root) {
        done.push(format!(
            "architecture: {} is configured; `harness bootstrap --boundaries` drafts its check",
            tool.name
        ));
    }

    for linter in crate::linters::unused(&project.root, std::slice::from_ref(&command)) {
        done.push(format!("linter: {} is configured and the gate does not run it; `harness bootstrap --linters` drafts its check", linter.name));
    }

    let ignore = project.dir().join(".gitignore");
    let mut wanted = vec!["local/".to_string()];
    if local_state {
        wanted.push("tasks/".to_string());
    }
    let existing: Vec<String> = if ignore.is_file() {
        fs::read_to_string(&ignore)
            .map_err(|error| HarnessError::new(format!("{}: {}", ignore.display(), error)))?
            .lines()
            .map(String::from)
            .collect()
    } else {
        Vec::new()
    };
    let missing: Vec<&String> = wanted
        .iter()
        .filter(|line| !existing.contains(line))
        .collect();
    if !missing.is_empty() || !ignore.is_file() {
        let mut all: Vec<String> = if existing.is_empty() {
            vec!["# Per-checkout runtime state is never committed.".to_string()]
        } else {
            Vec::new()
        };
        all.extend(existing);
        all.extend(missing.into_iter().cloned());
        util::atomic_write(
            &ignore,
            &format!("{}\n", all.join("\n")),
            util::DEFAULT_MODE,
        )?;
        done.push(format!("wrote {}", project.relative(&ignore)));
    }
    done.push(format!(
        "task records and handoffs live in {} (this engineer's home), not in the repository",
        paths::home().display()
    ));

    for line in crate::packs::recommendation_lines(&project.root) {
        done.push(line);
    }
    let verdict = contract::review(&project, "", "")?;
    let state = verdict
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if state == "pending" || state == "refused" {
        done.push(String::new());
        done.push(format!(
            "Project contract: {}.",
            contract::describe(&verdict)
        ));
    }
    Ok(done)
}

/// The project contract as a person would want it summarised.
pub fn describe_project(project: &Project) -> Result<Value> {
    let cfg = project.config()?;
    Ok(json!({
        "id": project.id(),
        "root": project.root.to_string_lossy(),
        "verify": cfg.gates.verify,
        "state_dir": cfg.state.dir,
        "dod_items": cfg.dod.item.iter().map(|item| Value::String(item.id.clone())).collect::<Vec<_>>(),
        "dod_disabled": cfg.dod.disable.iter().cloned().collect::<Vec<_>>(),
        "tools": cfg.tools.keys().cloned().collect::<Vec<_>>(),
        "rules": cfg.auth.rule.iter().map(|rule| Value::String(rule.id.clone())).collect::<Vec<_>>(),
    }))
}

/// A TOML table for a human to paste (used by commands that print suggested config).
pub fn render_table(values: &Map<String, Value>, header: &str) -> Result<String> {
    crate::toml_edit::format_table(header, values, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};
    use std::path::PathBuf;

    /// A scratch git repository called `name` with `files` written into it.
    fn repo(home: &Home, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let root = home.dir.path().join(name);
        testutil::repository(&root);
        for (path, text) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        root
    }

    fn tree(files: &[(&str, &str)]) -> util::TempDir {
        let dir = util::TempDir::new("gate-").unwrap();
        for (path, text) in files {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        dir
    }

    fn gate(files: &[(&str, &str)]) -> String {
        detect_gate(tree(files).path()).0
    }

    fn package(scripts: &str) -> String {
        format!("{{\"name\": \"app\", \"scripts\": {}}}", scripts)
    }

    fn read_contract(root: &Path) -> toml::Value {
        toml::from_str(
            &fs::read_to_string(root.join(".harness/project.toml"))
                .expect("the contract was written"),
        )
        .expect("the contract is valid TOML")
    }

    fn ignored(root: &Path, relative: &str) -> bool {
        let (code, _, _) = util::git(root, &["check-ignore", "-q", relative]);
        code == 0
    }

    // --- the gate -------------------------------------------------------------------------------------------

    #[test]
    fn a_makefile_variable_assignment_or_multi_target_rule_is_judged_like_make_judges_it() {
        // A rule with several targets names each of them.
        assert_eq!(
            gate(&[("Makefile", "check test: deps\n\t@true\n")]),
            "make check"
        );
        assert_eq!(
            gate(&[("Makefile", "lint verify:: deps\n\t@true\n")]),
            "make verify"
        );
        // Every assignment operator is a variable, not a target.
        for operator in [":=", "::=", ":::=", "=", "?=", "+=", "!="] {
            let makefile = format!("verify {} all\nbuild:\n\t@true\n", operator);
            assert_eq!(gate(&[("Makefile", &makefile)]), "", "{}", operator);
        }
        // The makefile make itself would read wins over one it would not.
        assert_eq!(
            gate(&[
                ("GNUmakefile", "test:\n\t@true\n"),
                ("Makefile.in", "verify:\n\t@true\n")
            ]),
            "make test"
        );
    }

    #[test]
    fn a_makefile_target_wins_over_package_json_and_a_makefile_without_one_lets_other_signals_decide(
    ) {
        assert_eq!(
            gate(&[
                ("Makefile", "test:\n\trun\n"),
                ("package.json", &package("{\"test\": \"jest\"}")),
            ]),
            "make test"
        );
        assert_eq!(
            gate(&[
                ("Makefile", "build:\n\tgo build\n"),
                ("go.mod", "module x\n")
            ]),
            "go test ./..."
        );
    }

    // --- environments ---------------------------------------------------------------------------------------

    fn kinds(found: &[Found]) -> Vec<(&'static str, String)> {
        found
            .iter()
            .map(|entry| (entry.kind, entry.what.clone()))
            .collect()
    }

    #[test]
    fn a_script_name_claims_a_level_by_its_words_and_other_scripts_claim_none() {
        for (name, level) in [
            ("test", Some("unit")),
            ("test:unit", Some("unit")),
            ("test:integration", Some("integration")),
            ("test-it", Some("integration")),
            ("integration", Some("integration")),
            ("test:api", Some("api")),
            ("contract-test", Some("api")),
            ("test:e2e", Some("e2e")),
            ("end-to-end", Some("e2e")),
            ("smoke", Some("e2e")),
            ("lint", None),
            ("build", None),
            ("edit", None),
            ("verify", None),
            ("db:migrate", None),
        ] {
            assert_eq!(level_of(name), level, "{}", name);
        }
    }

    #[test]
    fn the_four_scripts_init_reduces_to_one_gate_are_each_found_with_their_level() {
        // The repository of M8's "how it works today": `init` keeps only `npm run test`.
        let dir = tree(&[
            (
                "package.json",
                &package(
                    "{\"test\": \"jest\", \"test:integration\": \"jest -c it\", \"test:api\": \"jest -c api\", \
                     \"test:e2e\": \"playwright test\", \"lint\": \"eslint .\"}",
                ),
            ),
            ("playwright.config.ts", "export default {}\n"),
        ]);
        let found = find_environments(dir.path());
        assert_eq!(
            kinds(&found),
            vec![
                ("gate", "npm run test".to_string()),
                ("integration", "npm run test:integration".to_string()),
                ("api", "npm run test:api".to_string()),
                ("e2e", "npm run test:e2e".to_string()),
                ("e2e", "playwright.config.ts".to_string()),
            ]
        );
        let text = render_environments(&found);
        assert!(text.contains("nothing was run"), "{}", text);
        // The gate is `test`, so it stands for the unit rung: every rung is named.
        assert!(!text.contains("Nothing here names"), "{}", text);
    }

    #[test]
    fn init_drafts_the_levels_as_comments_and_names_the_missing_ones() {
        let home = Home::new("bootstrap-levels-");
        let written = |name: &str, scripts: &str, more: &[(&str, &str)]| {
            let root = home.dir.path().join(name);
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(root.join("package.json"), package(scripts)).unwrap();
            for (file, text) in more {
                std::fs::write(root.join(file), text).unwrap();
            }
            let said = init(&root, "", "", "", false, false).unwrap().join("\n");
            (
                std::fs::read_to_string(root.join(".harness/project.toml")).unwrap(),
                said,
            )
        };
        let four = "{\"test\": \"jest\", \"test:integration\": \"a\", \"test:api\": \"b\", \"test:e2e\": \"c\"}";
        let (text, said) = written("four", four, &[("playwright.config.ts", "")]);
        assert!(text.contains(
            "# Found: npm run test:integration (the `test:integration` script in package.json).\n# [[dod.item]]\n\
             # id = \"integration\"\n# level = \"integration\"\n# run = \"npm run test:integration\"\n# when = "
        ), "{text}");
        assert!(text.contains("# Also: playwright.config.ts (a Playwright configuration).\n# [[dod.item]]\n# id = \"e2e\""), "{text}");
        assert!(
            !text.contains("names these test levels") && !text.contains("api-tests"),
            "{text}"
        );
        assert!(
            said.contains(
                "test levels drafted as comments, for you to check: integration, api, e2e"
            ),
            "{said}"
        );
        // Nothing is switched on, and each draft works once its # is gone.
        let config: config::ProjectConfig = toml::from_str(&text).unwrap();
        assert!(config.dod.item.is_empty() && !config.risk.high.declared());
        let on: String = text
            .lines()
            .filter_map(|line| line.strip_prefix("# "))
            .filter(|line| line.starts_with("[[dod") || line.contains(" = "))
            .take(15)
            .map(|line| format!("{line}\n"))
            .collect();
        let config: config::ProjectConfig = toml::from_str(&on).unwrap();
        assert_eq!(
            config
                .dod
                .item
                .iter()
                .map(|item| item.level.as_str())
                .collect::<Vec<_>>(),
            ["integration", "api", "e2e"]
        );

        let (text, said) = written("one", "{\"verify\": \"jest\"}", &[]);
        let before = config::project_toml(
            &crate::paths::derive_project_id(&home.dir.path().join("one")),
            "one",
            "npm run verify",
            &detect_gate(&home.dir.path().join("one")).1,
            "",
        );
        let missing =
            "# No script or configuration names these test levels: unit, integration, api, e2e.\n";
        assert_eq!(
            text.replacen(missing, "", 1),
            before,
            "one command: the file it always was, and what is missing"
        );
        assert!(
            text.contains(missing) && !said.contains("test levels"),
            "{said}"
        );
        // A configuration without a script gets the command that usually runs it; one nobody can guess is left open.
        let found = [
            Found {
                kind: "integration",
                what: "go.mod".into(),
                source: "depends on Testcontainers: x".into(),
            },
            Found {
                kind: "e2e",
                what: "cypress.config.ts".into(),
                source: "a Cypress configuration".into(),
            },
        ];
        let text = draft_checks(&found);
        assert!(
            text.contains("# run = \"<the command that runs them>\"")
                && text.contains("# run = \"npx cypress run\""),
            "{text}"
        );
    }

    #[test]
    fn pipelines_services_containers_and_fixtures_are_found_where_they_are() {
        let dir = tree(&[
            ("Makefile", "test:\n\tgo test ./...\ntest-integration:\n\tgo test -tags it ./...\n"),
            ("go.mod", "module x\nrequire github.com/testcontainers/testcontainers-go v0.30.0\n"),
            (
                ".github/workflows/ci.yml",
                "jobs:\n  test:\n    services:\n      postgres:\n        image: postgres:16\n",
            ),
            (
                "docker-compose.yml",
                "# local stack\nservices:\n  db:\n    image: postgres\n    ports:\n      - \"5432:5432\"\n  \
                 cache:\n    image: redis\nvolumes:\n  data:\n",
            ),
            ("internal/store/testdata/rows.json", "[]\n"),
            ("node_modules/x/fixtures/skip.json", "{}\n"),
        ]);
        let found = find_environments(dir.path());
        assert_eq!(
            kinds(&found),
            vec![
                ("gate", "make test".to_string()),
                ("integration", "make test-integration".to_string()),
                ("integration", "go.mod".to_string()),
                ("ci", ".github/workflows/ci.yml".to_string()),
                ("services", "docker-compose.yml".to_string()),
                ("fixtures", "internal/store/testdata/".to_string()),
            ]
        );
        let text = render_environments(&found);
        assert!(text.contains("starts service containers"), "{}", text);
        assert!(
            text.contains("a compose file that starts db, cache"),
            "{}",
            text
        );
        assert!(text.contains("Nothing here names: api, e2e."), "{}", text);
    }

    #[test]
    fn an_empty_tree_says_nothing_was_found_and_names_every_level_missing() {
        let dir = tree(&[("README.md", "hello\n")]);
        let text = render_environments(&find_environments(dir.path()));
        assert!(text.contains("  nothing found"), "{}", text);
        assert!(
            text.contains("Nothing here names: unit, integration, api, e2e."),
            "{}",
            text
        );
    }

    // --- init -----------------------------------------------------------------------------------------------

    #[test]
    fn init_writes_the_contract_with_the_detected_gate() {
        let home = Home::new("bootstrap-");
        let root = repo(
            &home,
            "repo",
            &[("Makefile", "test:\n\tpython3 -m unittest\n")],
        );
        let done = init(&root, "", "", "Demo App", false, false).unwrap();
        let contract = read_contract(&root);
        assert_eq!(contract["gates"]["verify"].as_str(), Some("make test"));
        assert_eq!(contract["project"]["id"].as_str(), Some("demo-app"));
        assert_eq!(contract["project"]["name"].as_str(), Some("repo"));
        assert!(
            done.iter().any(|line| line
                == "verification gate: `make test` — Detected: the `test` target in the Makefile."),
            "{done:?}"
        );
    }

    #[test]
    fn an_explicit_verify_command_wins_over_detection() {
        let home = Home::new("bootstrap-");
        let root = repo(
            &home,
            "repo",
            &[("Makefile", "test:\n\tpython3 -m unittest\n")],
        );
        init(&root, "make lint test", "Payments", "", false, false).unwrap();
        let contract = read_contract(&root);
        assert_eq!(contract["gates"]["verify"].as_str(), Some("make lint test"));
        assert_eq!(contract["project"]["name"].as_str(), Some("Payments"));
    }

    #[test]
    fn init_keeps_per_checkout_state_out_of_git() {
        let home = Home::new("bootstrap-");
        let root = repo(&home, "repo", &[]);
        init(&root, "", "", "", false, false).unwrap();
        let lines: Vec<String> = fs::read_to_string(root.join(".harness/.gitignore"))
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        assert_eq!(
            lines,
            vec!["# Per-checkout runtime state is never committed.", "local/"]
        );
        assert!(ignored(&root, ".harness/local/focus"));
        assert!(!ignored(&root, ".harness/tasks/T-1/task.json"));
    }

    #[test]
    fn local_state_keeps_tasks_out_of_git_as_well() {
        let home = Home::new("bootstrap-");
        let root = repo(&home, "repo", &[]);
        let done = init(&root, "", "", "", true, false).unwrap();
        let lines: Vec<String> = fs::read_to_string(root.join(".harness/.gitignore"))
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        assert_eq!(
            lines,
            vec![
                "# Per-checkout runtime state is never committed.",
                "local/",
                "tasks/"
            ]
        );
        assert!(ignored(&root, ".harness/tasks/T-1/task.json"));
        // Tasks belong to the engineer now; init says so instead of promising to commit task records.
        let where_tasks = paths::home().display().to_string();
        assert!(
            done.iter()
                .any(|line| line.contains("engineer's home") && line.contains(&where_tasks)),
            "{done:?}"
        );
    }

    #[test]
    fn existing_ignore_lines_are_kept_and_only_missing_ones_added() {
        let home = Home::new("bootstrap-");
        let root = repo(&home, "repo", &[]);
        fs::create_dir_all(root.join(".harness")).unwrap();
        fs::write(root.join(".harness/.gitignore"), "custom/\nlocal/\n").unwrap();
        init(&root, "", "", "", true, false).unwrap();
        let lines: Vec<String> = fs::read_to_string(root.join(".harness/.gitignore"))
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        assert_eq!(lines, vec!["custom/", "local/", "tasks/"]);
    }

    #[test]
    fn init_refuses_to_overwrite_the_contract_without_force() {
        let home = Home::new("bootstrap-");
        let root = repo(&home, "repo", &[]);
        init(&root, "make one", "", "", false, false).unwrap();
        let before = fs::read(root.join(".harness/project.toml")).unwrap();
        let error = init(&root, "make two", "", "", false, false).unwrap_err();
        assert!(error.message.contains("--force"), "{}", error.message);
        assert_eq!(
            fs::read(root.join(".harness/project.toml")).unwrap(),
            before
        );
    }

    #[test]
    fn init_with_force_rewrites_the_contract_and_the_engineer_is_asked_about_a_weaker_gate() {
        let home = Home::new("bootstrap-");
        let root = repo(&home, "repo", &[]);
        let done = init(&root, "make one", "", "", false, false).unwrap();
        assert!(
            !done.iter().any(|line| line.contains("Project contract:")),
            "a first sight needs no approval: {done:?}"
        );
        assert!(contract::stored(&Project::new(&root)).is_some());
        let done = init(&root, "make two", "", "", false, true).unwrap();
        assert_eq!(
            read_contract(&root)["gates"]["verify"].as_str(),
            Some("make two")
        );
        let lines = fs::read_to_string(root.join(".harness/.gitignore")).unwrap();
        assert_eq!(lines.matches("local/").count(), 1);
        // A different verification command weakens what the engineer accepted: the human is asked.
        assert!(
            done.iter().any(|line| line.contains("Project contract:")),
            "{done:?}"
        );
    }

    #[test]
    fn without_a_gate_the_contract_says_nothing_was_detected() {
        let home = Home::new("bootstrap-");
        let root = repo(&home, "repo", &[("README.md", "# x\n")]);
        let done = init(&root, "", "", "", false, false).unwrap();
        assert_eq!(read_contract(&root)["gates"]["verify"].as_str(), Some(""));
        assert!(
            done.iter()
                .any(|line| line.starts_with("verification gate: Nothing detected")),
            "{done:?}"
        );
    }

    #[test]
    fn init_refuses_a_directory_whose_harness_is_the_machine_home() {
        let mut home = Home::new("bootstrap-");
        let root = home.dir.path().join("home-base");
        fs::create_dir_all(root.join(".harness")).unwrap();
        home.set_more("HARNESS_HOME", root.join(".harness").to_str().unwrap());
        let error = init(&root, "", "", "", false, false).unwrap_err();
        assert!(
            error.message.contains("machine home") && error.message.contains("not a project"),
            "{}",
            error.message
        );
        assert!(
            !root.join(".harness/project.toml").exists(),
            "nothing was written"
        );
    }

    // --- the summary and the paste-able table ---------------------------------------------------------------

    #[test]
    fn describe_project_summarises_the_contract_as_a_person_wants_it() {
        let home = Home::new("bootstrap-");
        let root = repo(&home, "repo", &[("Makefile", "test:\n\tcc\n")]);
        fs::create_dir_all(root.join(".harness")).unwrap();
        fs::write(
            root.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n\n[gates]\nverify = \"make test\"\n\n[[dod.item]]\nid = \"lint\"\ntext = \"Lint passes\"\nrun = \"make lint\"\n\n[dod]\ndisable = [\"pushed\"]\n\n[tools.deploy-staging]\nrun = \"make deploy\"\n",
        )
        .unwrap();
        let project = Project::new(&root);
        let summary = describe_project(&project).unwrap();
        assert_eq!(summary["id"], "demo");
        // The root is reported as it was given, not resolved, as the Python reports it.
        assert_eq!(summary["root"], root.to_string_lossy().as_ref());
        assert_eq!(summary["verify"], "make test");
        assert_eq!(summary["state_dir"], ".harness/tasks");
        assert_eq!(summary["dod_items"], json!(["lint"]));
        assert_eq!(summary["dod_disabled"], json!(["pushed"]));
        assert_eq!(summary["tools"], json!(["deploy-staging"]));
        assert_eq!(summary["rules"], json!([]));
    }

    #[test]
    fn render_table_pastes_a_table_a_person_can_edit() {
        let mut values = Map::new();
        values.insert("id".to_string(), Value::from("api-tests"));
        values.insert("run".to_string(), Value::from("make test-api"));
        assert_eq!(
            render_table(&values, "dod.item").unwrap(),
            "[dod.item]\nid = \"api-tests\"\nrun = \"make test-api\"\n"
        );
    }
}
