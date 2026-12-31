//! The linters a repository is already set up for, and a draft of the project check that runs each (M9).
//!
//! harness brings no style of its own: a team has chosen its rules, and a second set starts arguments. What is
//! configured and checked by nobody is what gets said, once, in `harness init` and `harness doctor`.
use std::fs;
use std::path::Path;

use crate::scripts;

pub struct Linter {
    pub name: &'static str,
    pub config: String,
    pub run: String,
    /// The setting that limits how complex a function may be, when the configuration has one.
    pub complexity: String,
    /// What it reads, for the `when` of the check.
    when: &'static str,
}

/// name, configuration file, a text that has to be in it, the command, the files it reads.
const KNOWN: [(&str, &str, &str, &str, &str); 32] = [
    (
        "eslint",
        "eslint.config.js",
        "",
        "npx --no-install eslint .",
        JS,
    ),
    (
        "eslint",
        "eslint.config.mjs",
        "",
        "npx --no-install eslint .",
        JS,
    ),
    (
        "eslint",
        "eslint.config.cjs",
        "",
        "npx --no-install eslint .",
        JS,
    ),
    (
        "eslint",
        "eslint.config.ts",
        "",
        "npx --no-install eslint .",
        JS,
    ),
    (
        "eslint",
        ".eslintrc.js",
        "",
        "npx --no-install eslint .",
        JS,
    ),
    (
        "eslint",
        ".eslintrc.cjs",
        "",
        "npx --no-install eslint .",
        JS,
    ),
    (
        "eslint",
        ".eslintrc.json",
        "",
        "npx --no-install eslint .",
        JS,
    ),
    (
        "eslint",
        ".eslintrc.yml",
        "",
        "npx --no-install eslint .",
        JS,
    ),
    ("eslint", ".eslintrc", "", "npx --no-install eslint .", JS),
    (
        "eslint",
        "package.json",
        "\"eslintConfig\"",
        "npx --no-install eslint .",
        JS,
    ),
    (
        "biome",
        "biome.json",
        "",
        "npx --no-install biome lint .",
        JS,
    ),
    (
        "biome",
        "biome.jsonc",
        "",
        "npx --no-install biome lint .",
        JS,
    ),
    ("ruff", "ruff.toml", "", "ruff check .", PY),
    ("ruff", ".ruff.toml", "", "ruff check .", PY),
    ("ruff", "pyproject.toml", "[tool.ruff", "ruff check .", PY),
    ("flake8", ".flake8", "", "flake8", PY),
    ("flake8", "setup.cfg", "[flake8]", "flake8", PY),
    ("flake8", "tox.ini", "[flake8]", "flake8", PY),
    ("pylint", ".pylintrc", "", "pylint --recursive=y .", PY),
    (
        "pylint",
        "pyproject.toml",
        "[tool.pylint",
        "pylint --recursive=y .",
        PY,
    ),
    (
        "golangci-lint",
        ".golangci.yml",
        "",
        "golangci-lint run",
        GO,
    ),
    (
        "golangci-lint",
        ".golangci.yaml",
        "",
        "golangci-lint run",
        GO,
    ),
    (
        "golangci-lint",
        ".golangci.toml",
        "",
        "golangci-lint run",
        GO,
    ),
    (
        "clippy",
        "clippy.toml",
        "",
        "cargo clippy --all-targets -- -D warnings",
        RS,
    ),
    (
        "clippy",
        ".clippy.toml",
        "",
        "cargo clippy --all-targets -- -D warnings",
        RS,
    ),
    (
        "clippy",
        "Cargo.toml",
        "lints.clippy]",
        "cargo clippy --all-targets -- -D warnings",
        RS,
    ),
    (
        "rubocop",
        ".rubocop.yml",
        "",
        "bundle exec rubocop",
        "\"**/*.rb\"",
    ),
    (
        "detekt",
        "detekt.yml",
        "",
        "./gradlew detekt",
        "\"**/*.kt\"",
    ),
    (
        "checkstyle",
        "checkstyle.xml",
        "",
        "mvn -q checkstyle:check",
        "\"**/*.java\"",
    ),
    (
        "swiftlint",
        ".swiftlint.yml",
        "",
        "swiftlint lint --strict",
        "\"**/*.swift\"",
    ),
    (
        "phpstan",
        "phpstan.neon",
        "",
        "vendor/bin/phpstan analyse",
        "\"**/*.php\"",
    ),
    (
        "shellcheck",
        ".shellcheckrc",
        "",
        "git ls-files -z '*.sh' | xargs -0 shellcheck",
        "\"**/*.sh\"",
    ),
];
const JS: &str = "\"**/*.js\", \"**/*.jsx\", \"**/*.ts\", \"**/*.tsx\"";
const PY: &str = "\"**/*.py\"";
const GO: &str = "\"**/*.go\"";
const RS: &str = "\"**/*.rs\"";

/// The names the usual linters give a limit on complexity.
const COMPLEXITY: [&str; 10] = [
    "cognitive-complexity",
    "cyclomatic",
    "gocyclo",
    "gocognit",
    "cyclop",
    "mccabe",
    "C901",
    "max-complexity",
    "complexity",
    "C90",
];

/// The linters whose configuration is in the repository. Nothing is run.
pub fn find(root: &Path) -> Vec<Linter> {
    let mut out: Vec<Linter> = Vec::new();
    for (name, config, holds, run, when) in KNOWN {
        let Ok(text) = fs::read_to_string(root.join(config)) else {
            continue;
        };
        if !text.contains(holds) || out.iter().any(|known| known.name == name) {
            continue;
        }
        let set = |line: &&str| {
            !["#", "//", ";"]
                .iter()
                .any(|mark| line.trim_start().starts_with(mark))
        };
        let complexity = COMPLEXITY
            .into_iter()
            .find(|word| text.lines().filter(set).any(|line| line.contains(word)));
        out.push(Linter {
            name,
            config: config.to_string(),
            run: run.to_string(),
            complexity: complexity.unwrap_or("").to_string(),
            when,
        });
    }
    out
}

/// Of [`find`], those that neither the gate nor a project check reaches, as far as their scripts can be followed.
pub fn unused(root: &Path, commands: &[String]) -> Vec<Linter> {
    let mut found = find(root);
    if found.is_empty() {
        return found;
    }
    let mut reached = commands.join("\n");
    for command in commands {
        for text in crate::loosened::runs(root, command).values() {
            reached.push_str(&format!("\n{text}"));
        }
    }
    found.retain(|linter| {
        let program = linter.name;
        !reached
            .split(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '-' | '_')))
            .any(|word| word == program)
    });
    found
}

/// The script this repository runs its linter with, when it has one: the team's own command beats a guessed one.
fn own_script(root: &Path) -> Option<String> {
    if scripts::MAKEFILES.iter().any(|name| {
        fs::read_to_string(root.join(name))
            .is_ok_and(|text| text.lines().any(|line| line.starts_with("lint:")))
    }) {
        return Some("make lint".to_string());
    }
    let package: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(root.join("package.json")).ok()?).ok()?;
    package.get("scripts")?.get("lint")?.as_str()?;
    Some("npm run lint".to_string())
}

/// `harness bootstrap --linters`: the checks to put into the project file. Nothing is written.
pub fn render(root: &Path, commands: &[String]) -> String {
    let literal = |text: &str| toml::Value::String(text.to_string()).to_string();
    let mut lines = vec!["# A draft for .harness/project.toml. Nothing was written or run: run each command once, then put in what passes.".to_string()];
    let (all, open) = (find(root), unused(root, commands));
    if all.is_empty() {
        lines.push(
            "# No linter is configured here that harness knows. A check may be any command."
                .to_string(),
        );
    }
    for linter in all
        .iter()
        .filter(|linter| !open.iter().any(|one| one.name == linter.name))
    {
        lines.push(format!(
            "# {} ({}) is run by the gate or a project check already.",
            linter.name, linter.config
        ));
    }
    let own = own_script(root);
    for (at, linter) in open.iter().enumerate() {
        let run = own
            .clone()
            .filter(|_| at == 0)
            .unwrap_or_else(|| linter.run.clone());
        lines.push(String::new());
        lines.push(match linter.complexity.as_str() {
            "" => format!(
                "# {} is configured in {}. It sets no limit on complexity that harness recognizes.",
                linter.name, linter.config
            ),
            word => format!(
                "# {} is configured in {}, with a limit on complexity (`{word}`).",
                linter.name, linter.config
            ),
        });
        lines.push(format!(
            "[[dod.item]]\nid = \"{}\"\ntext = \"{} finds nothing\"\nrun = {}\nwhen = [{}]",
            linter.name,
            linter.name,
            literal(&run),
            linter.when
        ));
    }
    lines.push(String::new());
    lines.push(
        "# Comments a task added that only repeat the line below them. Off unless you put it in:"
            .to_string(),
    );
    lines.push("# [[dod.item]]\n# id = \"comments\"\n# text = \"No new comment only repeats the code\"\n# run = \"harness comments scan --changed\"".to_string());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world(files: &[(&str, &str)]) -> crate::util::TempDir {
        let dir = crate::util::TempDir::new("linters-").unwrap();
        for (name, text) in files {
            fs::write(dir.path().join(name), text).unwrap();
        }
        dir
    }

    #[test]
    fn a_linter_the_repository_configures_is_drafted_and_nothing_else_is() {
        for (files, name, complexity) in [
            (
                &[(".golangci.yml", "linters:\n  enable: [gocyclo]\n")][..],
                "golangci-lint",
                "gocyclo",
            ),
            (
                &[("pyproject.toml", "[tool.ruff.lint]\nselect = [\"C901\"]\n")],
                "ruff",
                "C901",
            ),
            (
                &[(
                    "eslint.config.mjs",
                    "export default [{ rules: {} }]\n// complexity: 10\n",
                )],
                "eslint",
                "",
            ),
            (
                &[(
                    "Cargo.toml",
                    "[lints.clippy]\ncognitive_complexity = \"warn\"\n",
                )],
                "clippy",
                "complexity",
            ),
        ] {
            let dir = world(files);
            let found = find(dir.path());
            assert_eq!(
                found
                    .iter()
                    .map(|one| (one.name, one.complexity.as_str()))
                    .collect::<Vec<_>>(),
                [(name, complexity)]
            );
            let drafted = render(dir.path(), &[]);
            let read: toml::Table = drafted.parse().unwrap();
            assert_eq!(read["dod"]["item"][0]["id"].as_str(), Some(name));
        }
        let plain = world(&[
            ("Cargo.toml", "[package]\nname = \"a\"\n"),
            ("pyproject.toml", "[project]\nname = \"a\"\n"),
            ("package.json", "{}"),
        ]);
        assert!(find(plain.path()).is_empty());
        assert!(render(plain.path(), &[]).contains("No linter is configured"));
    }

    #[test]
    fn a_linter_the_gate_reaches_is_not_asked_for_again() {
        let dir = world(&[
            ("ruff.toml", ""),
            (".flake8", ""),
            (
                "Makefile",
                "verify: style\n\tpytest\nstyle:\n\truff check .\n",
            ),
        ]);
        let gate = ["make verify".to_string()];
        assert_eq!(
            unused(dir.path(), &gate)
                .iter()
                .map(|one| one.name)
                .collect::<Vec<_>>(),
            ["flake8"]
        );
        assert!(render(dir.path(), &gate).contains("# ruff (ruff.toml) is run by the gate"));
        // The team's own command is the one that is drafted.
        let own = world(&[
            ("biome.json", ""),
            (
                "package.json",
                "{\"scripts\": {\"lint\": \"biome lint src\"}}",
            ),
        ]);
        assert!(render(own.path(), &[]).contains("run = \"npm run lint\""));
    }
}
