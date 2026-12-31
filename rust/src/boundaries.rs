//! What a repository says about its own boundaries (M4, M5): who owns which directory, and which architecture
//! rules hold.
//!
//! * [`render`] drafts `[[owners.area]]` from the ownership files a repository already has, and an item for the
//!   architecture tool it already uses. It prints; a person puts it into `.harness/project.toml`.
//! * [`proven`] runs a rule on its own violating and clean samples before it runs on the code. A rule that reads
//!   nothing passes everywhere, and only the violating sample shows it.
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::config::OwnersConfig;
use crate::shell::quote;
use crate::util;

// --- owners ------------------------------------------------------------------------------------------------

const CODEOWNERS: [&str; 4] = [
    ".github/CODEOWNERS",
    "CODEOWNERS",
    "docs/CODEOWNERS",
    ".gitlab/CODEOWNERS",
];

/// One line of an ownership file: who, and the globs it gives them.
struct Claim {
    owner: String,
    globs: Vec<String>,
}

/// `[[owners.area]]` as somebody else's file suggests it.
#[derive(Default)]
struct Draft {
    source: String,
    areas: BTreeMap<String, Vec<String>>,
    /// What was left out, and why.
    left: Vec<String>,
}

/// The ownership file of the repository, by its path from the root.
pub fn ownership_file(root: &Path) -> Option<String> {
    CODEOWNERS
        .iter()
        .find(|name| root.join(name).is_file())
        .map(|name| name.to_string())
}

/// A CODEOWNERS pattern as globs from the root. `docs/` is a directory of that name anywhere, `/docs/` only the top one.
fn globs_of(pattern: &str) -> Vec<String> {
    let body = pattern.trim_start_matches('/').trim_end_matches('/');
    let anchored = pattern.starts_with('/') || body.contains('/');
    let base = if anchored || body.starts_with("**") {
        body.to_string()
    } else {
        format!("**/{body}")
    };
    let last = body.rsplit('/').next().unwrap_or(body);
    if pattern.ends_with('/') {
        return vec![format!("{base}/**")];
    }
    if last.contains('*') || last.contains('.') {
        return vec![base];
    }
    // `/apps/web` names a file or a directory.
    vec![base.clone(), format!("{base}/**")]
}

/// `@org/payments` is `payments`, `@ana` is `ana`; of an address only the name.
fn owner_name(raw: &str) -> String {
    let name = raw.trim_start_matches('@');
    let name = name.rsplit('/').next().unwrap_or(name);
    name.split('@').next().unwrap_or(name).to_string()
}

fn claims(text: &str, left: &mut Vec<String>) -> Vec<Claim> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.split(" #").next().unwrap_or("").trim();
        // GitLab's section headings: `[Docs]`, `^[Docs][2] @team`.
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with('[')
            || line.starts_with("^[")
        {
            continue;
        }
        let mut words = line.split_whitespace();
        let pattern = words.next().unwrap_or("");
        let owners: Vec<String> = words
            .map(owner_name)
            .filter(|name| !name.is_empty())
            .collect();
        if matches!(pattern, "*" | "/" | "/*" | "**" | "/**") {
            left.push(format!("`{pattern}`: everything else belongs to {}; an area for it would make every change cross", owners.join(", ")));
            continue;
        }
        let Some(owner) = owners.first() else {
            left.push(format!("`{pattern}`: nobody is named"));
            continue;
        };
        if owners.len() > 1 {
            left.push(format!(
                "`{pattern}` also names {}: an area has one owner",
                owners[1..].join(", ")
            ));
        }
        out.push(Claim {
            owner: owner.clone(),
            globs: globs_of(pattern),
        });
    }
    out
}

fn draft(root: &Path) -> Option<Draft> {
    let source = ownership_file(root)?;
    let text = fs::read_to_string(root.join(&source)).ok()?;
    let mut draft = Draft {
        source,
        ..Draft::default()
    };
    for claim in claims(&text, &mut draft.left) {
        let globs = draft.areas.entry(claim.owner).or_default();
        for glob in claim.globs {
            if !globs.contains(&glob) {
                globs.push(glob);
            }
        }
    }
    // In CODEOWNERS the last line wins; areas add up.
    let base = |glob: &str| glob.split('*').next().unwrap_or("").to_string();
    for (owner, globs) in &draft.areas {
        for (other, inner) in &draft.areas {
            for (wide, narrow) in globs
                .iter()
                .flat_map(|wide| inner.iter().map(move |narrow| (wide, narrow)))
            {
                if owner != other
                    && wide.ends_with("/**")
                    && !base(wide).is_empty()
                    && base(narrow).starts_with(&base(wide))
                {
                    draft.left.push(format!("`{narrow}` ({other}) lies inside `{wide}` ({owner}): a change there counts for both"));
                }
            }
        }
    }
    draft.left.dedup();
    Some(draft)
}

/// Whom the ownership file names for these files: its path, the names, and how many of the files were held
/// against it. The last line that fits a file decides.
pub fn reviewers(root: &Path, files: &[String]) -> Option<(String, Vec<String>, usize)> {
    let source = ownership_file(root)?;
    let text = fs::read_to_string(root.join(&source)).ok()?;
    let mut lines: Vec<(Vec<String>, Vec<String>)> = Vec::new();
    for line in text
        .lines()
        .map(|line| line.split(" #").next().unwrap_or("").trim())
    {
        if line.is_empty() || line.starts_with(['#', '[']) || line.starts_with("^[") {
            continue;
        }
        let mut words = line.split_whitespace();
        let pattern = words.next().unwrap_or("");
        let globs = if matches!(pattern, "/" | "/**") {
            vec!["**".to_string()]
        } else {
            globs_of(pattern)
        };
        lines.push((
            globs,
            words
                .map(owner_name)
                .filter(|name| !name.is_empty())
                .collect(),
        ));
    }
    let of = |file: &String| {
        lines
            .iter()
            .rfind(|(globs, _)| globs.iter().any(|glob| util::glob_match(file, glob)))
    };
    // A long file and a large repository together would take minutes.
    let read = files.len().min(10_000_000 / lines.len().max(1));
    let names: std::collections::BTreeSet<&String> = files[..read]
        .iter()
        .filter_map(of)
        .flat_map(|(_, names)| names)
        .collect();
    Some((source, names.into_iter().cloned().collect(), read))
}

/// The areas the project declared; without any, the ones its ownership file suggests. With where they are from.
pub fn areas(root: &Path, declared: &OwnersConfig) -> Option<(String, OwnersConfig)> {
    if !declared.areas.is_empty() {
        return Some((".harness/project.toml".to_string(), declared.clone()));
    }
    let draft = draft(root)?;
    let areas = draft
        .areas
        .into_iter()
        .map(|(owner, path)| crate::config::OwnerArea { owner, path })
        .collect();
    Some((draft.source, OwnersConfig { areas }))
}

/// Of these changed files, the ones no area covers.
pub fn uncovered<'a>(owners: &OwnersConfig, changed: &'a [String]) -> Vec<&'a str> {
    changed
        .iter()
        .map(String::as_str)
        .filter(|path| crate::tasks::owners_of(owners, path).is_empty())
        .collect()
}

// --- architecture tools ------------------------------------------------------------------------------------

/// An architecture tool this repository is set up for.
pub struct Tool {
    pub name: &'static str,
    pub config: String,
    /// How it is run on the code the configuration names.
    pub run: &'static str,
}

/// The tools whose configuration is in the repository. Nothing is run.
pub fn tools(root: &Path) -> Vec<Tool> {
    const KNOWN: [(&str, &str, &str, &str); 11] = [
        ("import-linter", ".importlinter", "", "lint-imports"),
        (
            "import-linter",
            "setup.cfg",
            "[importlinter",
            "lint-imports",
        ),
        (
            "import-linter",
            "pyproject.toml",
            "[tool.importlinter",
            "lint-imports",
        ),
        (
            "dependency-cruiser",
            ".dependency-cruiser.js",
            "",
            "npx --no-install depcruise {path}",
        ),
        (
            "dependency-cruiser",
            ".dependency-cruiser.cjs",
            "",
            "npx --no-install depcruise {path}",
        ),
        (
            "dependency-cruiser",
            ".dependency-cruiser.mjs",
            "",
            "npx --no-install depcruise {path}",
        ),
        (
            "dependency-cruiser",
            ".dependency-cruiser.json",
            "",
            "npx --no-install depcruise {path}",
        ),
        (
            "go-arch-lint",
            ".go-arch-lint.yml",
            "",
            "go-arch-lint check --project-path {path}",
        ),
        ("deptrac", "deptrac.yaml", "", "vendor/bin/deptrac analyse"),
        ("packwerk", "packwerk.yml", "", "bin/packwerk check"),
        (
            "ArchUnit",
            "build.gradle",
            "archunit",
            "./gradlew test --tests '*Arch*'",
        ),
    ];
    let mut out: Vec<Tool> = Vec::new();
    for (name, config, holds, run) in KNOWN {
        let found = match fs::read_to_string(root.join(config)) {
            Ok(text) => holds.is_empty() || text.contains(holds),
            Err(_) => false,
        };
        if found && !out.iter().any(|tool| tool.name == name) {
            out.push(Tool {
                name,
                config: config.to_string(),
                run,
            });
        }
    }
    out
}

// --- for a person ------------------------------------------------------------------------------------------

/// `harness bootstrap --boundaries`: a draft of both tables. Nothing is written.
pub fn render(root: &Path, owners: &OwnersConfig) -> String {
    let mut lines = vec!["# A draft for .harness/project.toml. Nothing was written: check it, then put in what is true.".to_string()];
    let literal = |text: &str| Value::String(text.to_string()).to_string();
    lines.push(String::new());
    if !owners.areas.is_empty() {
        lines.push(format!(
            "# Owners: {} area(s) are declared already.",
            owners.areas.len()
        ));
    } else if let Some(draft) = draft(root) {
        lines.push(format!("# Owners, from {}. It says who reviews a file; an area says who answers for the behaviour.", draft.source));
        for left in &draft.left {
            lines.push(format!("# - {left}"));
        }
        for (owner, globs) in &draft.areas {
            let globs: Vec<String> = globs.iter().map(|glob| literal(glob)).collect();
            lines.push(format!(
                "[[owners.area]]\nowner = {}\npath = [{}]\n",
                literal(owner),
                globs.join(", ")
            ));
        }
    } else {
        lines.push(
            "# Owners: no CODEOWNERS file to draft from. One table for each team:".to_string(),
        );
        lines.push(
            "# [[owners.area]]\n# owner = \"payments\"\n# path = [\"payments/**\"]".to_string(),
        );
    }
    lines.push(String::new());
    let found = tools(root);
    if found.is_empty() {
        lines.push("# Architecture rules: no architecture tool is configured here. A rule may be any command: `harness playbook technical-architecture`".to_string());
    }
    for tool in &found {
        lines.push(format!(
            "# {} is configured in {}. As a check of every task:",
            tool.name, tool.config
        ));
        lines.push(format!(
            "[[dod.item]]\nid = \"{}\"\ntext = \"The code keeps the boundaries of {}\"\nrun = {}",
            tool.name.to_lowercase(),
            tool.config,
            literal(&tool.run.replace("{path}", "src"))
        ));
        lines.push("# To have it prove itself first, write {path} in `run` and give it the code and two samples:".to_string());
        lines.push("# path = \"src\"\n# bad = \"<a sample that breaks a rule>\"\n# good = \"<a sample that breaks none>\"".to_string());
    }
    lines.join("\n")
}

// --- a rule that proves itself -----------------------------------------------------------------------------

/// The command of a project item, with the proof on its samples in front when it names them: the shell line to run,
/// or what is wrong with the item. `None` for an item without samples.
pub fn proven(id: &str, item: &Value) -> Option<Result<String, String>> {
    let text = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or("").trim();
    let (run, path, bad, good) = (text("run"), text("path"), text("bad"), text("good"));
    if item.get("bad").is_none() && item.get("good").is_none() {
        return None;
    }
    if path.is_empty() || bad.is_empty() || good.is_empty() || !run.contains("{path}") {
        return Some(Err(format!(
            "the rule `{id}` cannot be proven: it needs `path`, `bad` and `good`, and `{{path}}` in `run` where they go"
        )));
    }
    let on = |place: &str| run.replace("{path}", &quote(place));
    let say = |text: String| format!("echo {}", quote(&text));
    let real = on(path);
    Some(Ok(format!(
        "# rule {id}: {shown}\n\
         for sample in {bad_word} {good_word}; do\n\
         [ -e \"$sample\" ] || {{ echo \"rule {id} is not proven: there is no $sample\"; exit 1; }}\n\
         done\n\
         seen=$( (\n{on_bad}\n) 2>&1 ); code=$?\n\
         if [ $code -eq 0 ]; then {passes}; exit 1; fi\n\
         if [ $code -ge 126 ]; then printf '%s\\n' \"$seen\"; {broken}; exit 1; fi\n\
         seen=$( (\n{on_good}\n) 2>&1 ) || {{ printf '%s\\n' \"$seen\"; {fails}; exit 1; }}\n\
         {holds}\n\
         (\n{real}\n); code=$?\n\
         [ $code -eq 0 ] || {violated}\n\
         exit $code",
        shown = util::one_line(&real, 200),
        bad_word = quote(bad),
        good_word = quote(good),
        on_bad = on(bad),
        on_good = on(good),
        passes = say(format!("rule {id} is not proven: it passes on {bad}, which breaks it")),
        broken = say(format!("rule {id} is not proven: its command could not run")),
        fails = say(format!("rule {id} is not proven: it fails on {good}, which keeps it")),
        holds = say(format!("rule {id}: fails on {bad}, passes on {good}")),
        violated = say(format!("rule {id} is broken in {path}: {}", util::one_line(text("text"), 200))),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;
    use serde_json::json;

    fn tree(files: &[(&str, &str)]) -> TempDir {
        let dir = TempDir::new("boundaries-").unwrap();
        for (path, text) in files {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        dir
    }

    #[test]
    fn areas_are_drafted_from_codeowners_and_read_back_as_areas() {
        let dir = tree(&[(
            ".github/CODEOWNERS",
            "# who reviews\n*  @acme/everyone\n/payments/ @acme/payments @ana\n*.sql @acme/data\n/apps/web @acme/web # the shop\n\
             infra/ ops@acme.example\n/payments/ledger/ @acme/ledger\n/orphan/\n",
        )]);
        let text = render(dir.path(), &OwnersConfig::default());
        let parsed: toml::Value = toml::from_str(&text).unwrap();
        let owners: OwnersConfig = parsed.get("owners").unwrap().clone().try_into().unwrap();
        let of = |path: &str| crate::tasks::owners_of(&owners, path);
        assert_eq!(of("payments/charge.go"), ["payments"]);
        assert_eq!(of("db/a.sql"), ["data"]);
        assert_eq!(of("apps/web/index.ts"), ["web"]);
        assert_eq!(of("services/infra/x.tf"), ["ops"]);
        assert_eq!(of("payments/ledger/x.go"), ["ledger", "payments"]);
        assert!(
            of("README.md").is_empty(),
            "the catch-all is not an area: {text}"
        );
        for told in [
            "everyone",
            "also names ana",
            "`/orphan/`: nobody",
            "lies inside `payments/**` (payments)",
        ] {
            assert!(text.contains(told), "{told}: {text}");
        }
        assert!(!text.contains("acme.example"), "{text}");
    }

    #[test]
    fn a_repository_without_either_gets_examples_only() {
        let dir = tree(&[("pyproject.toml", "[project]\nname = \"x\"\n")]);
        let text = render(dir.path(), &OwnersConfig::default());
        assert!(
            text.lines()
                .all(|line| line.is_empty() || line.starts_with('#')),
            "{text}"
        );
        assert!(tools(dir.path()).is_empty() && ownership_file(dir.path()).is_none());
    }

    #[test]
    fn an_architecture_tool_is_found_by_its_configuration() {
        for (file, text, name) in [
            (".importlinter", "[importlinter]\n", "import-linter"),
            (
                "pyproject.toml",
                "[tool.importlinter]\nroot_package = \"a\"\n",
                "import-linter",
            ),
            (
                ".dependency-cruiser.cjs",
                "module.exports = {}\n",
                "dependency-cruiser",
            ),
            (
                "build.gradle",
                "testImplementation 'com.tngtech.archunit:archunit:1'\n",
                "ArchUnit",
            ),
        ] {
            let dir = tree(&[(file, text)]);
            let found = tools(dir.path());
            assert_eq!(found.len(), 1, "{file}");
            assert_eq!(found[0].name, name);
            let draft = render(dir.path(), &OwnersConfig::default());
            assert!(toml::from_str::<toml::Value>(&draft).is_ok(), "{draft}");
        }
    }

    #[test]
    fn a_rule_is_run_on_its_samples_first() {
        // `sh` is looked up on the process PATH, which the tests that hold the environment lock change.
        let _serial = crate::testutil::Env::none();
        let dir = tree(&[
            ("src/a.txt", "clean\n"),
            ("it's bad/a.txt", "infra\n"),
            ("good/a.txt", "clean\n"),
        ]);
        let run = |item: Value| {
            let line = proven("layer", &item).unwrap().unwrap();
            let out = std::process::Command::new("sh")
                .arg("-c")
                .arg(line)
                .current_dir(dir.path())
                .output()
                .unwrap();
            (
                out.status.code().unwrap(),
                String::from_utf8_lossy(&out.stdout).into_owned(),
            )
        };
        let rule = |run: &str, bad: &str| json!({"id": "layer", "text": "No infra", "run": run, "path": "src", "bad": bad, "good": "good"});
        let search = "test -d {path} && ! grep -rn infra {path}  # the rule";
        let (code, text) = run(rule(search, "it's bad"));
        assert_eq!(code, 0, "{text}");
        assert!(
            text.contains("rule layer: fails on it's bad, passes on good"),
            "{text}"
        );
        fs::write(dir.path().join("src/b.txt"), "x\ninfra\n").unwrap();
        let (code, text) = run(rule(search, "it's bad"));
        assert_eq!(code, 1);
        assert!(
            text.contains("src/b.txt:2:infra")
                && text.contains("rule layer is broken in src: No infra"),
            "{text}"
        );
        for (command, bad, why) in [
            ("true {path}", "it's bad", "it passes on it's bad"),
            ("false {path}", "it's bad", "it fails on good"),
            (search, "gone", "there is no gone"),
            ("no-such-tool-here {path}", "it's bad", "could not run"),
        ] {
            let (code, text) = run(rule(command, bad));
            assert!(
                code == 1 && text.contains("not proven") && text.contains(why),
                "{command}: {text}"
            );
        }
        assert!(
            proven("x", &json!({"run": "make x", "path": "src"})).is_none(),
            "an ordinary item"
        );
        assert!(proven(
            "x",
            &json!({"run": "make x", "path": "src", "bad": "b", "good": "g"})
        )
        .unwrap()
        .is_err());
    }
}
