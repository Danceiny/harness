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
            for found in make_rule().captures_iter(&text).flatten() {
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
    util::atomic_write(
        &project.config_path(),
        &config::project_toml(&identifier, &display, &command, &reason),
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
