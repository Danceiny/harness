//! Scenario rule packs (issue #233): readable TOML packs of `[[auth.rule]]` for a SaaS repository,
//! a China-cloud repository, customer on-site work and hardware benches, with ask/allow samples,
//! a repository recommendation that never enables anything by itself, and red-line irreversible
//! actions (eFuse burn, bootloader lock, flash erase).
//!
//! The packs live in `rust/data/packs/<name>.toml` and are compiled into the binary, like the
//! built-in policy. They use the existing `[[auth.rule]]` format, so a pack is adopted by writing
//! its rules into `.harness/project.toml` — `harness auth packs apply <name>`, run by the human in
//! their own terminal (or accepted like any contract tightening), never automatically.
//!
//! Everything here is offline: recommendations read the repository's files and dependencies, never
//! run anything, never write a file. The samples are replayed by `experiments/scn-02/`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::auth;
use crate::config;
use crate::paths::Project;
use crate::util::Result;

/// The packs, in the order they are shown: SaaS first, then China cloud, on-site and hardware.
pub const PACKS: [(&str, &str); 4] = [
    ("saas", include_str!("../data/packs/saas.toml")),
    ("cn-cloud", include_str!("../data/packs/cn-cloud.toml")),
    ("on-site", include_str!("../data/packs/on-site.toml")),
    ("hardware", include_str!("../data/packs/hardware.toml")),
];

/// The ask/allow samples for every rule of every pack, plus the dev/read-only commands that must
/// stay allowed. One JSON document beside the packs.
pub const SAMPLES: &str = include_str!("../data/packs/samples.json");

/// One rule of a pack, as read from its TOML, with its comment note and its samples.
#[derive(Debug, Clone)]
pub struct PackRule {
    pub id: String,
    pub scenario: String,
    pub level: String,
    pub scope: String,
    pub command: String,
    pub unless: String,
    pub reason: String,
    pub note: String,
    /// The `[[auth.rule]]` table as written, ready to be written into `project.toml`.
    pub raw: Value,
}

/// One pack.
#[derive(Debug, Clone)]
pub struct Pack {
    pub name: String,
    pub title: String,
    pub about: String,
    pub rules: Vec<PackRule>,
}

fn text_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// The first line of the TOML that says what the pack is for, from its header comment.
fn header(text: &str, prefix: &str) -> String {
    text.lines()
        .take_while(|line| line.starts_with('#'))
        .find_map(|line| line.strip_prefix(prefix))
        .map(|rest| rest.trim().to_string())
        .unwrap_or_default()
}

/// Every pack, parsed. A pack that does not parse or has no rules is left out; the tests hold the
/// shipped ones to parsing cleanly and every rule having samples.
pub fn all() -> Vec<Pack> {
    PACKS
        .iter()
        .filter_map(|(name, text)| parse(name, text).ok())
        .collect()
}

/// One pack by name.
pub fn get(name: &str) -> Option<Pack> {
    let wanted = name.trim().to_lowercase();
    PACKS
        .iter()
        .find(|(known, _)| *known == wanted)
        .and_then(|(name, text)| parse(name, text).ok())
}

fn parse(name: &str, text: &str) -> Result<Pack> {
    let path = Path::new(name);
    let raw = config::parse_toml(path, text)?;
    let title = header(text, "# harness rule pack:")
        .split_once(':')
        .map(|(_, rest)| rest.trim().to_string())
        .unwrap_or_else(|| name.to_string());
    let mut about = String::new();
    let mut lines = text.lines().take_while(|line| line.starts_with('#'));
    while let Some(line) = lines.next() {
        if line.starts_with("# harness rule pack:") {
            continue;
        }
        if let Some(rest) = line.strip_prefix("# ") {
            about.push_str(rest);
            for next in lines.by_ref() {
                if let Some(more) = next.strip_prefix("# ") {
                    about.push(' ');
                    about.push_str(more);
                } else {
                    break;
                }
            }
            break;
        }
    }
    let mut rules = Vec::new();
    if let Some(list) = raw
        .get("auth")
        .and_then(|auth| auth.get("rule"))
        .and_then(Value::as_array)
    {
        for entry in list {
            let id = text_of(entry, "id");
            if id.is_empty() {
                continue;
            }
            rules.push(PackRule {
                id,
                scenario: text_of(entry, "scenario"),
                level: text_of(entry, "level"),
                scope: text_of(entry, "scope"),
                command: text_of(entry, "command"),
                unless: text_of(entry, "unless"),
                reason: text_of(entry, "reason"),
                note: text_of(entry, "note"),
                raw: entry.clone(),
            });
        }
    }
    Ok(Pack {
        name: name.to_string(),
        title,
        about,
        rules,
    })
}

/// One sample command and the decision it must get: `ask`, `allow` or `deny`.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub rule: String,
    pub decision: String,
    pub command: String,
}

/// The samples of every pack, by pack name.
pub fn samples() -> std::result::Result<serde_json::Map<String, Value>, String> {
    let value: Value = serde_json::from_str(SAMPLES).map_err(|error| error.to_string())?;
    value
        .as_object()
        .cloned()
        .ok_or_else(|| "samples.json is not an object".to_string())
}

/// The rule samples of one pack: `(rule, decision, command)`.
pub fn rule_samples(pack: &str) -> Vec<Sample> {
    let Ok(map) = samples() else {
        return Vec::new();
    };
    map.get(pack)
        .and_then(|entry| entry.get("samples"))
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|item| Sample {
                    rule: text_of(item, "rule"),
                    decision: text_of(item, "decision"),
                    command: text_of(item, "command"),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The dev and read-only commands of one pack that must stay allowed.
pub fn dev_samples(pack: &str) -> Vec<String> {
    let Ok(map) = samples() else {
        return Vec::new();
    };
    map.get(pack)
        .and_then(|entry| entry.get("dev_allow"))
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The rule table of a pack as a TOML fragment to add to `.harness/project.toml`: every rule with
/// its `id`, `scenario`, `level`, `scope`, `command`, `unless`, `reason`, and its documentation note
/// as a comment above it. Readable, and the same format the file already uses.
pub fn render(name: &str) -> Option<String> {
    let pack = get(name)?;
    let mut out = vec![format!(
        "# harness rule pack: {} — {}",
        pack.name, pack.title
    )];
    for rule in &pack.rules {
        out.push(String::new());
        if !rule.note.is_empty() {
            out.push(format!("# {}", rule.note));
        }
        out.push("[[auth.rule]]".to_string());
        out.push(format!(
            "id = {}",
            config::toml_text(&Value::String(rule.id.clone())).unwrap_or_default()
        ));
        out.push(format!(
            "scenario = {}",
            config::toml_text(&Value::String(rule.scenario.clone())).unwrap_or_default()
        ));
        if !rule.level.is_empty() {
            out.push(format!(
                "level = {}",
                config::toml_text(&Value::String(rule.level.clone())).unwrap_or_default()
            ));
        }
        if !rule.scope.is_empty() {
            out.push(format!(
                "scope = {}",
                config::toml_text(&Value::String(rule.scope.clone())).unwrap_or_default()
            ));
        }
        out.push(format!(
            "command = {}",
            config::toml_text(&Value::String(rule.command.clone())).unwrap_or_default()
        ));
        if !rule.unless.is_empty() {
            out.push(format!(
                "unless = {}",
                config::toml_text(&Value::String(rule.unless.clone())).unwrap_or_default()
            ));
        }
        out.push(format!(
            "reason = {}",
            config::toml_text(&Value::String(rule.reason.clone())).unwrap_or_default()
        ));
    }
    Some(out.join("\n") + "\n")
}

/// The rules of a pack as the JSON objects `contract` compares and `auth` reads: what is written
/// into `project.toml`.
pub fn rule_tables(pack: &Pack) -> Vec<Value> {
    pack.rules.iter().map(|rule| rule.raw.clone()).collect()
}

// --- recommendation -----------------------------------------------------------------------------

/// One recommendation: the pack, what in the repository looks like it, and how many rules it adds.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub pack: String,
    pub title: String,
    /// Repository files or dependencies that matched, in a stable order.
    pub evidence: Vec<String>,
    /// Rules the pack adds, and the ones that are red lines.
    pub rules: usize,
    pub red: usize,
    /// Rules of the pack that are already in force in `.harness/project.toml` by id.
    pub present: usize,
}

impl Suggestion {
    /// "looks like a SaaS repo: `harness auth packs apply saas` adds 11 rules (3 red lines) — asks
    /// before vercel --prod, wrangler deploy, ..."
    pub fn line(&self) -> String {
        let Some(pack) = get(&self.pack) else {
            return String::new();
        };
        let remaining = self.rules.saturating_sub(self.present);
        let mut line = format!(
            "looks like {} ({}, {}): `harness auth packs apply {}` adds {} rule{}",
            self.title,
            self.evidence.join(", "),
            if remaining == self.rules {
                format!("{} in this repository", self.rules)
            } else {
                format!("{} more in this repository", remaining)
            },
            self.pack,
            remaining,
            if remaining == 1 { "" } else { "s" }
        );
        if self.red > 0 {
            line.push_str(&format!(
                " ({} red line{})",
                self.red,
                if self.red == 1 { "" } else { "s" }
            ));
        }
        let examples: Vec<String> = pack
            .rules
            .iter()
            .take(3)
            .map(|rule| {
                rule_samples(&self.pack)
                    .into_iter()
                    .find(|sample| sample.rule == rule.id && sample.decision == "ask")
                    .map(|sample| sample.command)
                    .unwrap_or_else(|| rule.id.clone())
            })
            .collect();
        line.push_str(&format!(" — asks before {}", examples.join(", ")));
        line
    }
}

fn contains_any(text: &str, needles: &[&str]) -> Option<String> {
    let lower = text.to_lowercase();
    needles
        .iter()
        .find(|needle| lower.contains(&needle.to_lowercase()))
        .map(|needle| needle.to_string())
}

/// Read one file of the repository, limited to a sane size; empty when missing.
fn read(root: &Path, name: &str) -> String {
    let path = root.join(name);
    let Ok(meta) = fs::metadata(&path) else {
        return String::new();
    };
    if !meta.is_file() || meta.len() > 1_000_000 {
        return String::new();
    }
    fs::read_to_string(&path).unwrap_or_default()
}

fn exists(root: &Path, name: &str) -> bool {
    root.join(name).exists()
}

/// Every file name at the top of the repository and one level down (except build output), so a
/// nested app (`apps/web/vercel.json`) is seen too. Stable order.
fn shallow_files(root: &Path) -> Vec<String> {
    const SKIP: [&str; 10] = [
        ".git",
        "node_modules",
        "target",
        "dist",
        "build",
        ".next",
        "vendor",
        "legacy",
        "tests",
        "__pycache__",
    ];
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(root) else {
        return found;
    };
    let mut names: Vec<_> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for name in names {
        if SKIP.contains(&name.as_str())
            || name.starts_with('.') && name != ".github" && name != ".harness"
        {
            continue;
        }
        let path = root.join(&name);
        let Ok(kind) = fs::metadata(&path) else {
            continue;
        };
        if kind.is_dir() {
            if name == ".harness" || name == ".github" {
                continue;
            }
            if let Ok(children) = fs::read_dir(&path) {
                let mut inner: Vec<String> = children
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect();
                inner.sort();
                for child in inner.into_iter().take(200) {
                    found.push(format!("{name}/{child}"));
                }
            }
        } else {
            found.push(name);
        }
    }
    found
}

/// Dependencies named in package.json, requirements.txt, pyproject.toml, go.mod, Cargo.toml and
/// similar manifests at the top of the repository.
fn dependency_text(root: &Path) -> String {
    let mut text = String::new();
    for name in [
        "package.json",
        "requirements.txt",
        "requirements-dev.txt",
        "pyproject.toml",
        "Pipfile",
        "go.mod",
        "Cargo.toml",
        "pom.xml",
        "build.gradle",
        "build.gradle.kts",
        "Gemfile",
        "composer.json",
        "pubspec.yaml",
    ] {
        let content = read(root, name);
        if !content.is_empty() {
            text.push_str(&format!("\n# {name}\n{content}"));
        }
    }
    text
}

/// What a repository looks like: the pack names it matches, with what matched.
pub fn recommend(root: &Path) -> Vec<Suggestion> {
    let files = shallow_files(root);
    let deps = dependency_text(root);
    let deps_lower = deps.to_lowercase();
    let all_text = files.join("\n").to_lowercase();
    let mut found: Vec<(String, Vec<String>)> = Vec::new();

    // SaaS: Vercel, Cloudflare Workers, Supabase, Stripe, Netlify, Firebase, Fly, Heroku.
    {
        let mut evidence = Vec::new();
        let mut hit = |name: &str| {
            if !evidence.iter().any(|known| known == name) {
                evidence.push(name.to_string());
            }
        };
        for name in [
            "vercel.json",
            ".vercel/project.json",
            "vercel.ts",
            "vercel.jsonc",
        ] {
            if all_text.split('\n').any(|line| line == name) {
                hit(name);
            }
        }
        if all_text.split('\n').any(|line| {
            line == "wrangler.toml" || line == "wrangler.jsonc" || line == "wrangler.json"
        }) {
            for line in all_text.split('\n') {
                if line == "wrangler.toml" || line == "wrangler.jsonc" || line == "wrangler.json" {
                    hit(line);
                }
            }
        }
        if all_text.split('\n').any(|line| {
            line == "supabase/config.toml"
                || line.ends_with("/config.toml") && line.starts_with("supabase/")
        }) {
            for line in all_text.split('\n') {
                if line == "supabase/config.toml" {
                    hit(line);
                }
            }
        }
        for (dep, shown) in [
            ("\"stripe\"", "stripe"),
            ("stripe===", "stripe"),
            ("@supabase/supabase-js", "@supabase/supabase-js"),
            ("\"vercel\"", "vercel"),
            ("\"wrangler\"", "wrangler"),
            ("\"firebase\"", "firebase"),
            ("\"netlify-cli\"", "netlify-cli"),
            ("\"@flydotio/dockerfile\"", "fly"),
            ("\"heroku\"", "heroku"),
        ] {
            if deps_lower.contains(dep) {
                hit(shown);
            }
        }
        if exists(root, "firebase.json") {
            hit("firebase.json");
        }
        if exists(root, "netlify.toml") {
            hit("netlify.toml");
        }
        if exists(root, "fly.toml") {
            hit("fly.toml");
        }
        if exists(root, "app.json") && read(root, "app.json").to_lowercase().contains("heroku") {
            hit("app.json");
        }
        if exists(root, "Procfile") {
            hit("Procfile");
        }
        if !evidence.is_empty() {
            found.push(("saas".to_string(), evidence));
        }
    }

    // cn-cloud: aliyun CLI, odpscmd, ossutil, lark-cli.
    {
        let mut evidence = Vec::new();
        let mut hit = |name: &str| {
            if !evidence.iter().any(|known| known == name) {
                evidence.push(name.to_string());
            }
        };
        for name in [".aliyun/config.json", "aliyun.config.json"] {
            if exists(root, name) {
                hit(name);
            }
        }
        if all_text
            .split('\n')
            .any(|line| line == "aliyun/config.json" || line == "aliyun.config.json")
        {
            hit(".aliyun/config.json");
        }
        if deps_lower.contains("aliyun") || deps_lower.contains("alibabacloud") {
            hit("aliyun dependency");
        }
        if deps_lower.contains("odps") || deps_lower.contains("maxcompute") {
            hit("odps dependency");
        }
        for name in ["odps_config.ini", "odps_config"] {
            if exists(root, name) {
                hit(name);
            }
        }
        if deps_lower.contains("ossutil")
            || deps_lower.contains("oss2")
            || deps_lower.contains("ali-oss")
        {
            hit("oss dependency");
        }
        if deps_lower.contains("lark-cli")
            || deps_lower.contains("@larksuiteoapi")
            || deps_lower.contains("larksuite")
            || deps_lower.contains("lark-oapi")
        {
            hit("lark dependency");
        }
        if files
            .iter()
            .any(|file| file.starts_with(".github/workflows/") || file == ".gitlab-ci.yml")
        {
            let ci = files
                .iter()
                .filter(|file| {
                    file.starts_with(".github/workflows/") || file.as_str() == ".gitlab-ci.yml"
                })
                .map(|file| read(root, file))
                .collect::<Vec<_>>()
                .join("\n")
                .to_lowercase();
            if contains_any(&ci, &["aliyun ", "odpscmd", "ossutil", "lark-cli"]).is_some() {
                hit("CI workflow uses aliyun/odpscmd/ossutil/lark-cli");
            }
        }
        if exists(root, ".lark")
            || exists(root, "lark.config.json")
            || exists(root, "lark.config.yaml")
        {
            hit("lark config");
        }
        if !evidence.is_empty() {
            found.push(("cn-cloud".to_string(), evidence));
        }
    }

    // on-site: SQL scripts and clients, database URLs in .env.
    {
        let mut evidence = Vec::new();
        let mut hit = |name: &str| {
            if !evidence.iter().any(|known| known == name) {
                evidence.push(name.to_string());
            }
        };
        if files
            .iter()
            .any(|file| file.to_lowercase().ends_with(".sql"))
        {
            let first = files
                .iter()
                .find(|file| file.to_lowercase().ends_with(".sql"))
                .cloned()
                .unwrap_or_default();
            hit(&first);
        }
        if files.iter().any(|file| {
            file.to_lowercase().ends_with(".sqlproj") || file.to_lowercase().ends_with(".bacpac")
        }) {
            hit("sqlproj");
        }
        for name in [".env", ".env.local", ".env.production"] {
            let content = read(root, name);
            if content.to_lowercase().contains("database_url=")
                || content.to_lowercase().contains("mssql://")
                || content.to_lowercase().contains("sqlserver://")
                || content.to_lowercase().contains("jdbc:sqlserver")
            {
                hit(name);
                break;
            }
        }
        if files.iter().any(|file| {
            file.starts_with("migrations/")
                || file.starts_with("db/migrations/")
                || file.starts_with("sql/")
        }) {
            hit("migrations/");
        }
        if deps_lower.contains("pyodbc")
            || deps_lower.contains("pymssql")
            || deps_lower.contains("psycopg")
            || deps_lower.contains("mysql2")
            || deps_lower.contains("mssql")
            || deps_lower.contains("pg") && deps_lower.contains("\"pg\"")
        {
            hit("database client dependency");
        }
        if files.iter().any(|file| {
            file == "sqlcmd" || file == "psql" || file == "mysql" || file.ends_with(".sqlcmd")
        }) {
            hit("sql scripts");
        }
        if !evidence.is_empty() {
            found.push(("on-site".to_string(), evidence));
        }
    }

    // hardware: PlatformIO, ESP-IDF, esptool, fastboot, nrfjprog, AWS IoT.
    {
        let mut evidence = Vec::new();
        let mut hit = |name: &str| {
            if !evidence.iter().any(|known| known == name) {
                evidence.push(name.to_string());
            }
        };
        for name in [
            "platformio.ini",
            "sdkconfig",
            "sdkconfig.defaults",
            "idf_component.yml",
            "flash_args",
            "partitions.csv",
        ] {
            if files
                .iter()
                .any(|file| file == name || file.ends_with(&format!("/{name}")))
            {
                hit(name);
            }
        }
        if files.iter().any(|file| {
            file == "CMakeLists.txt" && read(root, "CMakeLists.txt").to_lowercase().contains("idf")
        }) {
            hit("CMakeLists.txt (ESP-IDF)");
        }
        let sources = files
            .iter()
            .filter(|file| {
                file.ends_with(".sh")
                    || file.ends_with(".py")
                    || file.ends_with(".yaml")
                    || file.ends_with(".yml")
                    || file.ends_with(".json")
                    || file.ends_with(".ini")
                    || file.ends_with(".mk")
            })
            .take(120)
            .map(|file| read(root, file))
            .collect::<Vec<_>>()
            .join("\n")
            .to_lowercase();
        for (needle, shown) in [
            ("espefuse.py", "espefuse.py"),
            ("espefuse", "espefuse"),
            ("esptool.py", "esptool.py"),
            ("fastboot ", "fastboot"),
            ("nrfjprog", "nrfjprog"),
            ("aws iot ", "aws iot"),
        ] {
            if sources.contains(needle) {
                hit(shown);
            }
        }
        if deps_lower.contains("platformio")
            || deps_lower.contains("esptool")
            || deps_lower.contains("esp-idf")
            || deps_lower.contains("boto3") && sources.contains("iot")
        {
            hit("hardware dependency");
        }
        if !evidence.is_empty() {
            found.push(("hardware".to_string(), evidence));
        }
    }

    // The rules already in force in the project, so a pack that is already applied is not offered again.
    let in_force: BTreeSet<String> = config::load_project(&Project::new(root))
        .map(|cfg| cfg.auth.rule.iter().map(|rule| rule.id.clone()).collect())
        .unwrap_or_default();
    let mut suggestions = Vec::new();
    for (name, evidence) in found {
        let Some(pack) = get(&name) else { continue };
        let present = pack
            .rules
            .iter()
            .filter(|rule| in_force.contains(&rule.id))
            .count();
        if present == pack.rules.len() {
            continue; // every rule is already in the project
        }
        let red = pack
            .rules
            .iter()
            .filter(|rule| rule.level == auth::RED)
            .count();
        suggestions.push(Suggestion {
            pack: name,
            title: pack.title.clone(),
            evidence,
            rules: pack.rules.len(),
            red,
            present,
        });
    }
    suggestions
}

/// One line for `harness init` / `harness doctor`: the first recommendation, and how many more.
pub fn recommendation_lines(root: &Path) -> Vec<String> {
    let suggestions = recommend(root);
    if suggestions.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![format!(
        "Rule packs: {} — nothing is enabled until you run the command yourself in your own terminal (`harness auth packs show <name>` prints the rules).",
        suggestions[0].line()
    )];
    for other in suggestions.iter().skip(1) {
        lines.push(format!("  also {}", other.line()));
    }
    lines
}

/// Append a pack's rules to `.harness/project.toml` as the human's own decision. Returns the ids
/// added; refuses when the project has no contract or the pack is unknown. Tightening a contract
/// (adding tripwires) takes effect at once, so the accepted contract is updated after the write.
pub fn apply(project: &Project, name: &str) -> Result<(Vec<String>, String)> {
    let pack = get(name).ok_or_else(|| {
        crate::util::HarnessError::new(format!(
            "no rule pack named {} (have: {})",
            name,
            PACKS
                .iter()
                .map(|(name, _)| *name)
                .collect::<Vec<_>>()
                .join(", ")
        ))
    })?;
    if !project.initialized() {
        crate::bail!(
            "{} has no .harness/project.toml: run `harness init` here first",
            project.root.display()
        );
    }
    let path = project.config_path();
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let parsed = config::parse_toml(&path, &existing)?;
    let present: BTreeSet<String> = parsed
        .get("auth")
        .and_then(|auth| auth.get("rule"))
        .and_then(Value::as_array)
        .map(|rules| {
            rules
                .iter()
                .filter_map(|rule| rule.get("id").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let added: Vec<String> = pack
        .rules
        .iter()
        .map(|rule| rule.id.clone())
        .filter(|id| !present.contains(id))
        .collect();
    if added.is_empty() {
        return Ok((
            Vec::new(),
            format!(
                "{} is already applied: every rule is in .harness/project.toml",
                pack.name
            ),
        ));
    }
    let rendered = render(&pack.name).unwrap_or_default();
    // Keep every byte the human wrote; add a blank line and the block at the end.
    let mut next = existing.clone();
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    if !next.is_empty() {
        next.push('\n');
    }
    next.push_str(&rendered);
    // Check the result parses before writing: a pack must never leave the contract unreadable.
    let checked = config::parse_toml(&path, &next)?;
    let rules_now = checked
        .get("auth")
        .and_then(|auth| auth.get("rule"))
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let _ = rules_now;
    crate::util::atomic_write(&path, &next, crate::util::DEFAULT_MODE)?;
    // Adding tripwires only tightens the contract, so the accepted contract is brought up to date.
    let verdict = crate::contract::review(project, "", "")?;
    let state = verdict.get("state").and_then(Value::as_str).unwrap_or("");
    if state == "pending" || state == "refused" {
        crate::bail!(
            "wrote the rules, but the project contract could not be updated: {}",
            crate::contract::describe(&verdict)
        );
    }
    config::forget();
    auth::forget();
    let count = added.len();
    Ok((
        added,
        format!(
            "applied {} to .harness/project.toml: {} rule(s) added",
            pack.name, count
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pack_parses_and_every_rule_is_well_formed() {
        assert_eq!(all().len(), PACKS.len(), "every shipped pack parses");
        let mut ids = BTreeSet::new();
        for pack in all() {
            assert!(!pack.rules.is_empty(), "{} has no rules", pack.name);
            for rule in &pack.rules {
                assert!(ids.insert(rule.id.clone()), "duplicate rule id {}", rule.id);
                assert!(!rule.scenario.is_empty(), "{} has no scenario", rule.id);
                assert!(!rule.command.is_empty(), "{} has no command", rule.id);
                assert!(!rule.reason.is_empty(), "{} has no reason", rule.id);
                assert!(
                    !rule.note.is_empty(),
                    "{} has no documentation note",
                    rule.id
                );
                assert!(
                    rule.level.is_empty() || rule.level == "red" || rule.level == "scenario",
                    "{}: level {}",
                    rule.id,
                    rule.level
                );
            }
        }
    }

    #[test]
    fn every_rule_has_ask_and_allow_samples_that_match() {
        let map = samples().expect("samples.json parses");
        for pack in all() {
            let list = rule_samples(&pack.name);
            let dev = dev_samples(&pack.name);
            assert!(!dev.is_empty(), "{} has no dev samples", pack.name);
            for rule in &pack.rules {
                let mine: Vec<&Sample> = list
                    .iter()
                    .filter(|sample| sample.rule == rule.id)
                    .collect();
                assert!(
                    mine.iter().any(|sample| sample.decision == "ask"),
                    "{} has no ask sample",
                    rule.id
                );
                assert!(
                    mine.iter().any(|sample| sample.decision == "allow"),
                    "{} has no allow sample",
                    rule.id
                );
            }
            for sample in &list {
                assert!(
                    pack.rules.iter().any(|rule| rule.id == sample.rule),
                    "{}: sample names an unknown rule {}",
                    pack.name,
                    sample.rule
                );
            }
            assert!(map.contains_key(&pack.name));
        }
    }

    #[test]
    fn rendered_packs_are_valid_toml_rules() {
        for (name, _) in PACKS {
            let text = render(name).expect("a pack renders");
            let parsed = config::parse_toml(Path::new(name), &text).expect("rendered TOML parses");
            let rules = parsed
                .get("auth")
                .and_then(|auth| auth.get("rule"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            assert_eq!(
                rules.len(),
                get(name).unwrap().rules.len(),
                "{name}: every rule rendered"
            );
        }
    }

    #[test]
    fn recommendations_read_repository_files_and_never_write() {
        let home = crate::testutil::Home::new("packs-rec-");
        let root = home.dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        // A SaaS repository: vercel.json and the stripe package.
        fs::write(root.join("vercel.json"), "{}").unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"dependencies": {"stripe": "^17.0.0"}}"#,
        )
        .unwrap();
        let before: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        let found = recommend(&root);
        assert_eq!(
            found.iter().map(|s| s.pack.as_str()).collect::<Vec<_>>(),
            ["saas"]
        );
        assert!(
            found[0].line().contains("harness auth packs apply saas"),
            "{}",
            found[0].line()
        );
        assert!(
            found[0].line().contains("asks before"),
            "{}",
            found[0].line()
        );
        let after: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(before.len(), after.len(), "recommendation writes nothing");
        assert!(
            !root.join(".harness").exists(),
            "recommendation creates no .harness"
        );

        // A hardware repository: platformio.ini and an espefuse call in a script.
        let bench = home.dir.path().join("bench");
        fs::create_dir_all(&bench).unwrap();
        fs::write(
            bench.join("platformio.ini"),
            "[env:esp32dev]\nplatform = espressif32\n",
        )
        .unwrap();
        fs::write(
            bench.join("flash.sh"),
            "espefuse.py burn_efuse FLASH_CRYPT_CNT\n",
        )
        .unwrap();
        let found = recommend(&bench);
        assert!(found.iter().any(|s| s.pack == "hardware"), "{found:?}");

        // An on-site repository: a .sql file and a .env with a database URL.
        let site = home.dir.path().join("site");
        fs::create_dir_all(&site).unwrap();
        fs::write(site.join("report.sql"), "select 1;\n").unwrap();
        fs::write(
            site.join(".env"),
            "DATABASE_URL=postgres://user:pass@db.example.com/app\n",
        )
        .unwrap();
        let found = recommend(&site);
        assert!(found.iter().any(|s| s.pack == "on-site"), "{found:?}");
        assert!(!found.iter().any(|s| s.pack == "saas"), "{found:?}");

        // An empty repository recommends nothing.
        let empty = home.dir.path().join("empty");
        fs::create_dir_all(&empty).unwrap();
        assert!(recommend(&empty).is_empty());
    }

    #[test]
    fn red_lines_are_marked_and_irreversible_ones_are_red() {
        let hardware = get("hardware").unwrap();
        for id in [
            "hardware.espefuse.burn",
            "hardware.esptool.erase_flash",
            "hardware.fastboot.lock",
            "hardware.fastboot.unlock",
            "hardware.nrfjprog.erase",
        ] {
            let rule = hardware.rules.iter().find(|rule| rule.id == id).expect(id);
            assert_eq!(rule.level, "red", "{id} is a red line");
            assert_eq!(
                rule.scenario, "data-loss",
                "{id} is in the red data-loss scenario"
            );
        }
    }
}
