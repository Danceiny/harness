//! The basics good teams keep by habit, asked for by name when the work calls for them: how a change
//! is undone, who looks after the release, which teams agreed, what happens after an incident.
//!
//! Each is a generic Definition-of-Done item that appears only where it applies: from a layer upward
//! (`task` P5 … `platform` P9, each keeping the ones below it), on a change that is hard to take back,
//! or on an incident. What can be read from the record is read from it (a task that watches the
//! release, one that owns the root cause); the rest is a section of the handoff. harness sees that the
//! section says something, not that it is right: that is for whoever reviews it.
use std::sync::OnceLock;

use regex::Regex;

use crate::handoff;
use crate::position::{asked_from, Position};
use crate::tasks::{layer_code, layer_rank, ItemResult, Task};

/// One of the basics.
pub struct Fundamental {
    pub id: &'static str,
    pub text: &'static str,
    /// The lowest layer it is asked at, whatever changed; empty when only something else asks for it.
    pub from: &'static str,
    /// The handoff section that answers it.
    pub section: &'static str,
    pub asks: &'static str,
}

pub const ROLLOUT: &str = "## Rollout";
pub const ROLLOUT_ASKS: &str = "which version, the steps and the number checked between them, what has to go first, and who is told";
pub const ROLLBACK: &str = "## Rollback";
pub const ROLLBACK_ASKS: &str = "the step that undoes it, what tells you to take it, and what it does not undo (data, messages already sent)";

pub const FUNDAMENTALS: [Fundamental; 17] = [
    Fundamental {
        id: "scope",
        text: "Who it is for, what shows it worked and what is left out are written down",
        from: "module",
        section: crate::requirements::SCOPE,
        asks: "who it is for, the number or observation that shows it worked, and what this does not do",
    },
    Fundamental {
        id: "reproduced",
        text: "The defect was seen failing before it was seen fixed",
        from: "",
        section: "## Reproduction",
        asks: "why it could not be shown failing, and what was seen instead",
    },
    Fundamental {
        id: "tested",
        text: "A test that could have failed shows it",
        from: "module",
        section: "## Tests",
        asks: "what was run instead, or why no test can show this",
    },
    Fundamental {
        id: "reviewed",
        text: "Somebody other than its author read the change",
        from: "system",
        section: "",
        asks: "",
    },
    Fundamental {
        id: "debt",
        text: "What was left for later has an owner and a date",
        from: "",
        section: "",
        asks: "",
    },
    Fundamental {
        id: "rollback",
        text: "How this is undone is written down",
        from: "module",
        section: ROLLBACK,
        asks: ROLLBACK_ASKS,
    },
    Fundamental {
        id: "rollout",
        text: "How it goes out is written down",
        from: "system",
        section: ROLLOUT,
        asks: ROLLOUT_ASKS,
    },
    Fundamental {
        id: "decided",
        text: "The decision is on record with who made it",
        from: "system",
        section: "## Decisions",
        asks: "what was decided, by whom, and the option that lost",
    },
    Fundamental {
        id: "observed",
        text: "Somebody looks at it after release",
        from: "system",
        section: "",
        asks: "`harness task watch \"<the number and what it should be>\" --in 7d` leaves a task that comes due then",
    },
    Fundamental {
        id: "agreed",
        text: "Every team this affects is named, with who decides",
        from: "cross_org",
        section: handoff::OWNER_MAP,
        asks: "one row per team: behavior | owner | consumers | decider | evidence",
    },
    Fundamental {
        id: "adoption",
        text: "Who moves, by when, and what is retired is written down",
        from: "platform",
        section: "## Adoption",
        asks: "who has to move and by when, how they are helped, and what is switched off at the end",
    },
    Fundamental {
        id: "worth",
        text: "What it is worth, and what would stop it, is written down",
        from: "platform",
        section: "## Worth",
        asks: "what it brings and costs, what is not done because of it, and the number and date at which it is stopped",
    },
    Fundamental {
        id: "parts",
        text: "Every acceptance item has a part that carries it, and the parts are done",
        from: "",
        section: "",
        asks: "",
    },
    Fundamental {
        id: "accepted",
        text: "The customer confirmed this version",
        from: "",
        section: "## Acceptance",
        asks: "who at the customer confirmed, which version, in which environment, when, and each change they agreed to",
    },
    Fundamental {
        id: "versions",
        text: "The versions that were tried together are written down",
        from: "",
        section: "## Versions",
        asks: "which device, firmware, app and service versions were tried together, and which were not",
    },
    Fundamental {
        id: "timeline",
        text: "The incident has a timeline and an impact",
        from: "",
        section: "## Timeline",
        asks: "who was affected and how much, then when it started, was noticed, was stopped and was over (UTC, each with its source)",
    },
    Fundamental {
        id: "aftermath",
        text: "What was changed by hand is put back, and the cause has an owner",
        from: "",
        section: "## Temporary changes",
        asks: "each step taken by hand and how it was put back, or `none`",
    },
];

/// Paths whose change outlives a revert of the commit: schemas, pipelines, what runs in production.
fn hard_to_undo(path: &str) -> bool {
    static PATHS: OnceLock<Regex> = OnceLock::new();
    PATHS
        .get_or_init(|| {
            Regex::new(r"(?i)(?:^|/)(?:migrations?|db/migrate|alembic/versions|flyway|liquibase|helm|charts|k8s|kubernetes|terraform)/|\.tf$|\.(?:up|down)\.sql$|(?:^|/)V\d[\w.]*__\w+\.sql$")
                .expect("hard to undo paths")
        })
        .is_match(path)
}

/// What a changed path is, when a mistake in it costs more than a revert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Weight {
    Data,
    Contract,
    Infrastructure,
    Sensitive,
    Core,
}

fn weight(path: &str, core: &[String]) -> Option<(Weight, String)> {
    static DATA: OnceLock<Regex> = OnceLock::new();
    static CONTRACT: OnceLock<Regex> = OnceLock::new();
    static SENSITIVE: OnceLock<Regex> = OnceLock::new();
    let data = DATA.get_or_init(|| Regex::new(r"(?i)(?:^|/)(?:migrations?|db/migrate|alembic/versions|flyway|liquibase)/|\.(?:up|down)\.sql$|(?:^|/)V\d[\w.]*__\w+\.sql$|(?:^|/)schema\.(?:sql|rb|prisma)$").expect("data paths"));
    let contract = CONTRACT.get_or_init(|| Regex::new(r"(?i)\.(?:proto|thrift|avsc|graphqls?|idl)$|(?:^|/)[\w.-]*(?:openapi|swagger)[\w.-]*\.(?:ya?ml|json)$").expect("contract paths"));
    let sensitive = SENSITIVE.get_or_init(|| Regex::new(r"(?i)(?:^|[/_.-])(?:payments?|billing|refunds?|checkout|invoices?|ledger|pricing|auth|authn|authz|oauth|sso|permissions?|rbac|acl|crypto)(?:[/_.-]|$)").expect("sensitive paths"));
    if is_prose(path) || crate::loosened::is_test(path) {
        return None;
    }
    let (weight, what) = if data.is_match(path) {
        (Weight::Data, "changes the structure of data")
    } else if contract.is_match(path) {
        (Weight::Contract, "is a contract others call by")
    } else if hard_to_undo(path) {
        (Weight::Infrastructure, "changes what production runs on")
    } else if core.iter().any(|glob| crate::util::glob_match(path, glob)) {
        (Weight::Core, "is named under `[core]` in this project")
    } else if is_code(path) && sensitive.is_match(path) {
        (Weight::Sensitive, "handles money or access")
    } else {
        return None;
    };
    Some((weight, format!("{} {}", path, what)))
}

/// Code that ships: not a test, not prose.
pub fn is_product_code(path: &str) -> bool {
    is_code(path) && !crate::loosened::is_test(path)
}

/// The version a package file gives its package. None when it gives none, or one that is not for release.
fn version_in(path: &str, text: &str) -> Option<String> {
    static LINE: OnceLock<Regex> = OnceLock::new();
    static RELEASED: OnceLock<Regex> = OnceLock::new();
    let toml = |tables: &[&[&str]]| {
        let held: toml::Table = text.parse().ok()?;
        tables.iter().find_map(|keys| {
            let mut value = held.get(keys[0])?;
            for key in &keys[1..] {
                value = value.get(key)?;
            }
            value.as_str().map(String::from)
        })
    };
    let found = match path.rsplit('/').next()? {
        "Cargo.toml" => toml(&[&["package", "version"], &["workspace", "package", "version"]]),
        "pyproject.toml" => toml(&[&["project", "version"], &["tool", "poetry", "version"]]),
        "package.json" | "plugin.json" | "manifest.json" | "composer.json" => {
            serde_json::from_str::<serde_json::Value>(text).ok()?.get("version")?.as_str().map(String::from)
        }
        "pubspec.yaml" | "Chart.yaml" | "gradle.properties" | "setup.cfg" | "build.gradle" | "build.gradle.kts" => LINE
            .get_or_init(|| Regex::new(r#"(?m)^\s*version(?:Name)?\s*[:= ]\s*["']?([^"'\s#]+)"#).expect("version lines"))
            .captures(text)
            .map(|found| found[1].to_string()),
        "VERSION" => Some(text.trim().to_string()),
        _ => None,
    }?;
    let released = RELEASED.get_or_init(|| Regex::new(r"^v?\d+(?:\.\d+)+(?:[-+.]?[0-9A-Za-z.]+)*$").expect("versions"));
    let lower = found.to_lowercase();
    (released.is_match(&found) && !["snapshot", "dev"].iter().any(|mark| lower.contains(mark))).then_some(found)
}

fn is_package(path: &str) -> bool {
    let names = ["Cargo.toml", "pyproject.toml", "package.json", "plugin.json", "manifest.json", "composer.json", "pubspec.yaml", "Chart.yaml", "gradle.properties", "setup.cfg", "build.gradle", "build.gradle.kts", "VERSION"];
    path.rsplit('/').next().is_some_and(|name| names.contains(&name)) && !is_sample(path) && !is_made(path)
}

/// A package that only stands in for one: a fixture, an example.
fn is_sample(path: &str) -> bool {
    let folders = ["test", "tests", "__tests__", "testdata", "fixtures", "example", "examples"];
    path.split('/').any(|part| folders.contains(&part.to_lowercase().as_str()))
}

/// Fetched or generated: nobody wrote it for this change.
fn is_made(path: &str) -> bool {
    static MADE: OnceLock<Regex> = OnceLock::new();
    MADE.get_or_init(|| Regex::new(r"(?i)(?:^|/)(?:vendor|node_modules|third_party|dist|generated|__generated__)/|\.(?:pb|gen|generated|min)\.\w+$|_(?:pb2|generated)\.\w+$").expect("generated paths"))
        .is_match(path)
}

/// The release this change makes: a package's version is no longer what it was.
pub fn release(task: &Task, changed: &[String]) -> Option<String> {
    if !changed.iter().any(|path| is_package(path)) {
        return None;
    }
    crate::loosened::edited(std::path::Path::new(&task.root), task, is_package).into_iter().find_map(|(path, before, now)| {
        let (before, now) = (version_in(&path, &before?)?, version_in(&path, &now)?);
        (before != now).then(|| format!("this releases {now}, {before} before ({path})"))
    })
}

/// Files and new lines of code from which a change is more than one task's worth: chosen on the merges of
/// this repository, so that a rename across sixteen files is below it.
const LARGE: (usize, usize) = (8, 400);

/// Why this change is large, said as a reason: a new component, or much new code over many files.
pub fn large(task: &Task, changed: &[String]) -> Option<String> {
    let root = std::path::Path::new(&task.root);
    let ours = |path: &str| is_product_code(path) && !is_made(path);
    let files = changed.iter().filter(|path| ours(path)).count();
    let added = crate::loosened::edited(root, task, is_package).into_iter().find_map(|(path, before, _)| {
        let (directory, _) = path.rsplit_once('/')?;
        let holds = changed.iter().any(|other| ours(other) && other.starts_with(&format!("{directory}/")));
        (before.is_none() && holds).then(|| format!("it adds a component ({directory})"))
    });
    if added.is_some() || files < LARGE.0 {
        return added;
    }
    let lines = crate::loosened::added_lines(root, task, ours).len();
    (lines >= LARGE.1).then(|| format!("it changes {files} files of code and adds {lines} lines"))
}

/// What in a change costs more than a revert when it is wrong.
pub fn weights(changed: &[String], core: &[String]) -> Vec<String> {
    changed.iter().filter_map(|path| weight(path, core)).map(|(_, why)| why).collect()
}

/// The contract others call by that is among these files, said as a reason.
pub fn contract_in(changed: &[String]) -> Option<String> {
    changed.iter().filter_map(|path| weight(path, &[])).find(|(weight, _)| *weight == Weight::Contract).map(|(_, why)| why)
}

/// The data structure or infrastructure among these files, said as a reason.
pub fn structure_in(changed: &[String]) -> Option<String> {
    changed.iter().filter_map(|path| weight(path, &[])).find(|(weight, _)| matches!(weight, Weight::Data | Weight::Infrastructure)).map(|(_, why)| why)
}

/// The basics a layer asks for of this engineer.
pub fn added_at(layer: &str) -> String {
    asked_at(layer).join(", ")
}

fn asked_at(layer: &str) -> Vec<&'static str> {
    let position = crate::position::current();
    let asked = |known: &&Fundamental| {
        let from = asked_from(position, known.id, known.from);
        !from.is_empty() && layer_rank(layer) >= layer_rank(from)
    };
    FUNDAMENTALS.iter().filter(asked).map(|known| known.id).collect()
}

fn is_code(path: &str) -> bool {
    static CODE: OnceLock<Regex> = OnceLock::new();
    CODE.get_or_init(|| Regex::new(r"(?i)\.(?:rs|py|go|[cm]?[jt]sx?|vue|svelte|java|kt|scala|rb|php|cs|swift|m|mm|c|cc|cpp|h|hpp|ex|exs|dart|lua|sql|sh)$").expect("code paths"))
        .is_match(path)
}

/// The changed files a reviewer reads, as they stand: a later edit of one is read again.
fn digest(task: &Task, changed: &[String]) -> String {
    let mut seen = String::new();
    for path in changed.iter().filter(|path| !is_prose(path) && !crate::loosened::is_test(path)) {
        let held = std::fs::read(std::path::Path::new(&task.root).join(path)).unwrap_or_default();
        seen.push_str(&format!("{}\0{}\0", path, crate::util::digest(&String::from_utf8_lossy(&held), 32)));
    }
    crate::util::digest(&seen, 16)
}

/// Record that somebody other than the author read the change. `human`: this process is the human.
pub fn review(task: &mut Task, project: &crate::paths::Project, evidence: &str, given: &str, human: bool) -> crate::util::Result<()> {
    let root = std::path::PathBuf::from(&task.root);
    let changed = crate::tasks::changed_files(&root, task)?.unwrap_or_default();
    let digest = digest(task, &changed);
    if given != digest {
        crate::bail!("missing or stale --review digest: `harness dod check` shows what to read and its digest");
    }
    if evidence.trim().is_empty() {
        crate::bail!("say what was read and what was looked for, with --evidence");
    }
    let by = crate::loosened::somebody_else(task, project, evidence, human)?;
    if let Some((clause, _)) = by.starts_with("the human,").then(|| crate::requirements::denial(&by, "")).flatten() {
        crate::bail!("the message says \u{201c}{clause}\u{201d}: that is not a yes");
    }
    task.change_review = Some(crate::loosened::Looked {
        digest,
        evidence: format!("{} [{by}]", evidence.trim()),
        at: crate::util::iso(crate::util::now()),
    });
    crate::tasks::note(task, "dod.attest reviewed");
    crate::tasks::save(task)
}

/// Lines the change adds that leave something for later and name neither a task nor an issue.
fn unowned(task: &Task) -> Vec<String> {
    static MARK: OnceLock<Regex> = OnceLock::new();
    static OWNED: OnceLock<Regex> = OnceLock::new();
    let mark = MARK.get_or_init(|| Regex::new(r"(?:^|\s)(?://|#|/\*|\*|--|<!--|;).*?(?:\b(?:TODO|FIXME|HACK|XXX)\b|临时方案|临时处理)").expect("markers"));
    let owned = OWNED.get_or_init(|| Regex::new(r"\bT-[\w-]+|#\d+|https?://|\b[A-Z][A-Z0-9]+-\d+\b").expect("owners"));
    crate::loosened::added_lines(std::path::Path::new(&task.root), task, is_code)
        .into_iter()
        .filter(|(_, line)| mark.is_match(line) && !owned.is_match(line))
        .map(|(file, line)| format!("{}: {}", file, crate::util::one_line(&line, 80)))
        .collect()
}

/// A run of this task that passed and, by its name, went further than a unit test.
fn integration_run(task: &Task) -> Option<String> {
    static FURTHER: OnceLock<Regex> = OnceLock::new();
    let further = FURTHER.get_or_init(|| Regex::new(r"(?i)integration|e2e|end.to.end|migrat|contract|\bapi\b|集成|端到端|接口|迁移").expect("levels"));
    crate::claims::projects(task).iter().flat_map(|project| crate::evidence::entries(project, 0, &task.id)).rev().find_map(|row| {
        let text = |field: &str| row.get(field).and_then(serde_json::Value::as_str).unwrap_or("").to_string();
        let passed = row.get("exit_code").and_then(serde_json::Value::as_i64) == Some(0);
        (passed && further.is_match(&format!("{} {}", text("command"), text("label")))).then(|| text("id"))
    })
}

fn is_prose(path: &str) -> bool {
    let name = path.to_lowercase();
    [".md", ".mdx", ".rst", ".adoc", ".txt"].iter().any(|end| name.ends_with(end))
        && !name.ends_with("requirements.txt")
        && !name.ends_with("cmakelists.txt")
}

pub fn is_incident(task: &Task) -> bool {
    task.severity == "incident"
}

/// The title says a defect is fixed, and not one of wording or layout.
pub fn is_fix(task: &Task) -> bool {
    static FIX: OnceLock<Regex> = OnceLock::new();
    static SMALL: OnceLock<Regex> = OnceLock::new();
    let fix = FIX.get_or_init(|| Regex::new(r"(?i)\b(?:fix(?:es|ed|ing)?|bugs?|bugfix|hotfix|regression|defect)\b|修复|修\s*bug|缺陷|故障").expect("fix titles"));
    let small = SMALL.get_or_init(|| Regex::new(r"(?i)\b(?:typos?|wording|lint|format(?:ting)?|comments?|docs?|spelling|warnings?)\b|错别字|文案|注释|格式|排版").expect("small fix titles"));
    fix.is_match(&task.title) && !small.is_match(&task.title)
}

/// A command of this task that failed and, later, passed.
fn failed_then_passed(task: &Task) -> Option<String> {
    let mut red = std::collections::BTreeSet::new();
    for project in crate::claims::projects(task) {
        for row in crate::evidence::entries(&project, 0, &task.id) {
            let Some(command) = row.get("command").and_then(serde_json::Value::as_str) else { continue };
            let passed = row.get("exit_code").and_then(serde_json::Value::as_i64) == Some(0);
            if passed && red.contains(command) {
                return Some(command.to_string());
            }
            if !passed {
                red.insert(command.to_string());
            }
        }
    }
    None
}

/// Why this basic is asked of this task, or None when it is not.
fn because(known: &Fundamental, task: &Task, changed: &Option<Vec<String>>, core: &[String], position: Option<&Position>, release: Option<&String>) -> Option<String> {
    if matches!(known.id, "timeline" | "aftermath") {
        return is_incident(task).then(|| "this is an incident".to_string());
    }
    // Nothing shipped, nothing to take back or look after: a question answered, a decision prepared.
    // Prose alone is decided on and agreed; it is not run, so there is nothing to roll back or watch.
    if let Some(paths) = changed {
        let runs = paths.iter().any(|path| !is_prose(path));
        if paths.is_empty() || (!runs && matches!(known.id, "scope" | "rollout" | "rollback" | "observed" | "adoption" | "tested" | "reviewed" | "accepted" | "versions")) {
            return None;
        }
    }
    if known.id == "reproduced" {
        let code = changed.as_ref().is_some_and(|paths| paths.iter().any(|path| !is_prose(path)));
        return (code && is_fix(task)).then(|| "this fixes a defect".to_string());
    }
    let code = |paths: &Vec<String>| paths.iter().any(|path| is_product_code(path));
    let weights: Vec<(Weight, String)> = changed.iter().flatten().filter_map(|path| weight(path, core)).collect();
    let heavy = |wanted: &[Weight]| weights.iter().find(|(weight, _)| wanted.contains(weight)).map(|(_, why)| why.clone());
    match known.id {
        "debt" | "parts" => return None, // read from the lines and the parts themselves, in `results`
        "tested" => {
            let structure = heavy(&[Weight::Data]);
            if structure.is_some() {
                return structure;
            }
            if !changed.as_ref().is_some_and(code) {
                return None;
            }
            if let Some(why) = heavy(&[Weight::Contract, Weight::Sensitive, Weight::Core]) {
                return Some(why);
            }
        }
        "reviewed" if !weights.is_empty() => return Some(weights[0].1.clone()),
        "decided" => {
            if let Some(why) = heavy(&[Weight::Data, Weight::Contract]) {
                return Some(why);
            }
        }
        _ => {}
    }
    if matches!(known.id, "rollout" | "rollback" | "observed") && release.is_some() {
        return release.cloned();
    }
    let from = asked_from(position, known.id, known.from);
    if !from.is_empty() && layer_rank(&task.layer)? >= layer_rank(from)? {
        return Some(format!("asked from {} up", layer_code(from)));
    }
    if known.id == "rollback" {
        let path = changed.as_ref()?.iter().find(|path| hard_to_undo(path))?;
        return Some(format!("reverting the commit does not undo {}", path));
    }
    None
}

/// The basics this task owes, each with its verdict.
pub fn results(task: &Task, changed: &Option<Vec<String>>, others: &[Task], core: &[String], position: Option<&Position>) -> Vec<ItemResult> {
    let mut found = Vec::new();
    let release = changed.as_ref().and_then(|changed| release(task, changed));
    for known in &FUNDAMENTALS {
        let unowned = if known.id == "debt" && changed.iter().flatten().any(|path| is_code(path)) { unowned(task) } else { Vec::new() };
        let why = if unowned.is_empty() { because(known, task, changed, core, position, release.as_ref()) } else { Some(unowned.join("; ")) };
        let split = if known.id == "parts" { crate::breakdown::verdict(task, others) } else { None };
        let Some(why) = why.or_else(|| split.as_ref().map(|_| String::new())) else { continue };
        let written = !known.section.is_empty() && handoff::section_excerpt(task, known.section).is_some();
        let related = |other: &&Task| other.related.contains(&task.id) && other.state != "cancelled";
        let (pass, detail) = match known.id {
            "reproduced" if !written => match failed_then_passed(task) {
                Some(command) => (true, format!("`{}` failed, then passed", crate::util::one_line(&command, 80))),
                None => (false, format!(
                    "{}: no command failed and then passed. Take the fix out (`git stash`), run the check with `harness prove -- <command>`, put it back and run it again; or add `{}` to the handoff — {}",
                    why, known.section, known.asks
                )),
            },
            "debt" => (false, format!(
                "left for later with no owner: {}. Finish it, or `harness task debt \"<what>\" --cost \"<what it costs meanwhile>\" --in 30d` and put the task's id in the comment",
                crate::util::one_line(&why, 400)
            )),
            "reviewed" => {
                let changed = changed.clone().unwrap_or_default();
                let digest = digest(task, &changed);
                match task.change_review.as_ref().filter(|seen| seen.digest == digest) {
                    Some(seen) => (true, format!("read: {}", crate::util::one_line(&seen.evidence, 140))),
                    None => (false, format!(
                        "{}{}. A separate agent session reads the diff, or the human says yes in the chat (name the message, M-…) or in their own terminal. \
                         Each finding becomes an item, `harness dod add \"<finding>\" -t {}`; when none is open: `harness dod attest reviewed -t {} --review {} --evidence \"<what was read and looked for, or M-…>\"`",
                        why, if task.change_review.is_some() { ", and it changed after it was read" } else { "" }, task.id, task.id, digest
                    )),
                }
            }
            "tested" if !written => {
                let data = changed.iter().flatten().any(|path| matches!(weight(path, core), Some((Weight::Data, _))));
                let run = data.then(|| integration_run(task)).flatten();
                if let Some(run) = run {
                    (true, format!("run against a real dependency: {}", run))
                } else if data {
                    (false, format!(
                        "{}: a unit test does not show that. Apply it to a real database, `harness prove --label integration -- <command>`; or add `{}` to the handoff — {}",
                        why, known.section, known.asks
                    ))
                } else if crate::loosened::tests_changed(std::path::Path::new(&task.root), task) {
                    (true, "the change comes with a test".to_string())
                } else {
                    (false, format!("{}, and no test changed with it: add one, or add `{}` to the handoff — {}", why, known.section, known.asks))
                }
            }
            // The answer to a question somebody else decides is the decision, with who made it.
            "decided" if !written => match crate::requirements::decided(task) {
                Some(ask) => (true, format!("answered in {}", ask)),
                None => (false, format!("{}: add `{}` to the handoff — {}", why, known.section, known.asks)),
            },
            "observed" => match others.iter().filter(related).find(|other| other.title.starts_with(WATCH)) {
                Some(watch) => (true, format!("watched by {}", watch.id)),
                None => (false, format!("{}: {}", why, known.asks)),
            },
            "parts" => split.unwrap_or_default(),
            "aftermath" => {
                let dated = |other: &&Task| other.state == "done" || other.deadline.is_some();
                let owner = others.iter().filter(related).filter(dated).find(|other| !is_watch(other));
                match (written, owner) {
                    (true, Some(owner)) => (true, format!("the cause is with {}", owner.id)),
                    (false, _) => (false, format!("{}: add `{}` to the handoff — {}", why, known.section, known.asks)),
                    (true, None) => (
                        false,
                        format!(
                            "{}: nobody owns the cause by a date: `harness task improve \"<what will be different>\" --in 14d -t {}`",
                            why, task.id
                        ),
                    ),
                }
            }
            _ if written => (true, format!("in the handoff, `{}`", known.section)),
            _ => (false, format!("{}: add `{}` to the handoff — {}", why, known.section, known.asks)),
        };
        found.push(ItemResult {
            id: known.id.to_string(),
            text: known.text.to_string(),
            source: "generic".to_string(),
            status: if pass { "pass" } else { "fail" }.to_string(),
            detail,
            ..Default::default()
        });
    }
    found
}

/// The start of the title of a task that looks at a release later.
pub const WATCH: &str = "Watch: ";

/// The start of the title of a task that owns something left for later.
pub const DEBT: &str = "Debt: ";

/// The start of the title of a task that does something differently after a look back.
pub const IMPROVE: &str = "Improve: ";

/// Not the owner of an incident's cause: a look at a release, or something left for later.
fn is_watch(task: &Task) -> bool {
    task.title.starts_with(WATCH) || task.title.starts_with(DEBT)
}

/// What each layer adds, for `harness dod list`.
pub fn by_layer(task: &Task) -> String {
    let mut owed = asked_at(&task.layer);
    if is_fix(task) {
        owed.push("reproduced");
    }
    if is_incident(task) {
        owed.extend(["timeline", "aftermath"]);
    }
    owed.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks;
    use crate::testutil::Home;

    fn owed(task: &Task, changed: &[&str]) -> Vec<(String, String)> {
        let changed = Some(changed.iter().map(|path| path.to_string()).collect());
        results(task, &changed, &tasks::all_tasks().unwrap(), &["src/trade/**".to_string()], None)
            .into_iter()
            .map(|item| (item.id, item.status))
            .collect()
    }

    fn write(task: &Task, sections: &str) {
        let path = handoff::path_for(task);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(path, format!("{}\n{}", text, sections)).unwrap();
    }

    #[test]
    fn each_layer_keeps_the_basics_below_it_and_small_work_owes_none() {
        let _home = Home::new("basics-layer-");
        let dir = crate::util::TempDir::new("basics-layer-").unwrap();
        let mut task = tasks::create(dir.path(), Some(dir.path()), "t", "", "", None, true, &["x"], &[], &[], None).unwrap();
        for (layer, ids) in [
            ("", ""),
            ("task", ""),
            ("module", "scope tested rollback"),
            ("system", "scope tested reviewed rollback rollout decided observed"),
            ("cross_org", "scope tested reviewed rollback rollout decided observed agreed"),
            ("platform", "scope tested reviewed rollback rollout decided observed agreed adoption worth"),
        ] {
            task.layer = layer.to_string();
            let ids: Vec<String> = ids.split_whitespace().map(str::to_string).collect();
            let found: Vec<String> = owed(&task, &["src/a.rs"]).into_iter().map(|(id, _)| id).collect();
            assert_eq!(found, ids, "{}", layer);
        }
        assert!(owed(&task, &[]).is_empty(), "work that changed nothing");
        let ids = |paths: &[&str]| owed(&task, paths).into_iter().map(|(id, _)| id).collect::<Vec<_>>();
        assert_eq!(ids(&["docs/design.md"]), ["decided", "agreed", "worth"], "prose is not rolled back or watched");
        assert_eq!(ids(&["requirements.txt"]).len(), 9, "a dependency list is not prose");
        task.layer = String::new();
        for (path, asked) in [("db/migrations/7_drop.sql", true), ("infra/main.tf", true), ("docs/migration.md", false), ("src/helm.rs", false)] {
            assert_eq!(!owed(&task, &[path]).is_empty(), asked, "{}", path);
        }
    }

    /// A repository with these files committed, and a task begun on it.
    fn begun(home: &Home, name: &str, files: &[(&str, &str)]) -> (std::path::PathBuf, Task) {
        let repo = home.dir.path().join(name);
        crate::testutil::repository(&repo);
        put(&repo, files);
        for args in [&["add", "-A"][..], &["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "x"]] {
            assert_eq!(crate::util::git(&repo, args).0, 0);
        }
        let task = tasks::create(&repo, Some(&repo), name, "", "", None, true, &["x"], &[], &[], Some(false)).unwrap();
        (repo, task)
    }

    fn put(repo: &std::path::Path, files: &[(&str, &str)]) {
        for (path, text) in files {
            std::fs::create_dir_all(repo.join(path).parent().unwrap()).unwrap();
            std::fs::write(repo.join(path), text).unwrap();
        }
    }

    #[test]
    fn a_new_version_is_a_release_and_owes_how_it_goes_out_whatever_the_layer() {
        let home = Home::new("basics-release-");
        for (at, (path, before, after, releases)) in [
            ("Cargo.toml", "[package]\nname = \"a\"\nversion = \"0.2.7\"\n", "[package]\nname = \"a\"\nversion = \"0.2.8\"\n", true),
            ("web/package.json", r#"{"version": "1.0.0"}"#, r#"{"version": "1.1.0-rc.1"}"#, true),
            ("pyproject.toml", "[project]\nversion = \"1.0\"\n", "[project]\nversion = \"1.1\"\n", true),
            ("app/build.gradle", "android {\n  versionName \"1.0.0\"\n}\n", "android {\n  versionName \"1.0.1\"\n}\n", true),
            ("VERSION", "1.0.0\n", "1.0.1\n", true),
            // A dependency, a development version, a fixture and a file of the change's own are not releases.
            ("Cargo.toml", "[package]\nversion = \"0.2.7\"\n[dependencies.b]\nversion = \"1.0\"\n", "[package]\nversion = \"0.2.7\"\n[dependencies.b]\nversion = \"2.0\"\n", false),
            ("package.json", r#"{"version": "1.0.0", "dependencies": {"b": "1.0.0"}}"#, r#"{"version": "1.0.0", "dependencies": {"b": "2.0.0"}}"#, false),
            ("gradle.properties", "version=1.0.0\n", "version=1.1.0-SNAPSHOT\n", false),
            ("tests/fixtures/package.json", r#"{"version": "1.0.0"}"#, r#"{"version": "1.1.0"}"#, false),
            ("package.json", "", r#"{"version": "1.1.0"}"#, false),
        ].into_iter().enumerate() {
            let held = if before.is_empty() { ("a.py", "a = 1\n") } else { (path, before) };
            let (repo, task) = begun(&home, &format!("release-{at}"), &[held]);
            put(&repo, &[(path, after)]);
            let ids: Vec<String> = owed(&task, &[path]).into_iter().map(|(id, _)| id).collect();
            assert_eq!(ids, if releases { &["rollback", "rollout", "observed"][..] } else { &[] }, "{at} {path}");
        }
    }

    #[test]
    fn much_new_code_or_a_new_component_is_large_and_a_wide_small_edit_is_not() {
        let home = Home::new("basics-large-");
        let names: Vec<String> = (0..16).map(|n| format!("src/part{n}.py")).collect();
        let old: Vec<(&str, &str)> = names.iter().map(|name| (name.as_str(), "a = 1\n")).collect();
        let changed = |files: &[(&str, &str)]| files.iter().map(|(path, _)| path.to_string()).collect::<Vec<_>>();
        let long: String = (0..60).map(|n| format!("b{n} = {n}\n")).collect();
        for (at, (files, wanted)) in [
            (names[..8].iter().map(|name| (name.as_str(), long.as_str())).collect::<Vec<_>>(), "it changes 8 files of code and adds 480 lines"),
            (vec![("apps/desktop/package.json", "{}"), ("apps/desktop/main.ts", "x\n")], "it adds a component (apps/desktop)"),
            (names.iter().map(|name| (name.as_str(), "a = 2\n")).collect(), ""),
            (names[..7].iter().map(|name| (name.as_str(), long.as_str())).collect(), ""),
            (vec![("vendor/x/package.json", "{}"), ("vendor/x/main.js", "x\n")], ""),
            (vec![("package.json", "{}"), ("main.ts", "x\n")], ""),
        ].into_iter().enumerate() {
            let (repo, task) = begun(&home, &format!("large-{at}"), &old);
            put(&repo, &files);
            assert_eq!(large(&task, &changed(&files)).unwrap_or_default(), wanted, "{at}");
            let line = crate::breakdown::suggestion(&task);
            assert_eq!(line.is_some_and(|line| line.contains("P6") && line.contains(wanted)), !wanted.is_empty(), "{at}");
        }
    }

    #[test]
    fn a_defect_is_seen_failing_first() {
        let home = Home::new("basics-fix-");
        let repo = home.dir.path().join("repo");
        crate::testutil::repository(&repo);
        let new = |title: &str| tasks::create(&repo, Some(&repo), title, "", "", None, true, &["x"], &[], &[], Some(false)).unwrap();
        let task = new("Fix the double refund");
        let prove = |command: &str| tasks::prove(&crate::paths::Project::new(&repo), &crate::evidence::CommandSpec::Shell(command.into()), "", &task.id, None, &[]).unwrap();
        assert_eq!(owed(&task, &["src/a.rs"]), [("reproduced".to_string(), "fail".to_string())]);
        prove("test -f fixed");
        std::fs::write(repo.join("fixed"), "").unwrap();
        prove("test -d .");
        assert_eq!(owed(&task, &["src/a.rs"])[0].1, "fail", "another command passing shows nothing");
        prove("test -f fixed");
        assert_eq!(owed(&task, &["src/a.rs"])[0].1, "pass");
        for title in ["Fix a typo in the refund page", "Add refunds", "修复文案错别字"] {
            assert!(owed(&new(title), &["src/a.rs"]).is_empty(), "{}", title);
        }
        assert_eq!(owed(&new("修复重复退款"), &["src/a.rs"]).len(), 1);
        assert!(owed(&new("Fix the guide"), &["guide.md"]).is_empty());
    }

    #[test]
    fn what_a_change_touches_decides_what_it_owes() {
        let _home = Home::new("basics-weight-");
        let dir = crate::util::TempDir::new("basics-weight-").unwrap();
        let task = tasks::create(dir.path(), Some(dir.path()), "t", "", "", None, true, &["x"], &[], &[], None).unwrap();
        for (path, ids) in [
            ("db/migrations/7_add.sql", "tested reviewed rollback decided"),
            ("prisma/schema.prisma", "tested reviewed decided"),
            ("api/openapi.yaml", "reviewed decided"),
            ("proto/order.proto", "reviewed decided"),
            ("infra/main.tf", "reviewed rollback"),
            ("src/refund/service.go", "tested reviewed"),
            ("src/auth.rs", "tested reviewed"),
            ("src/trade/order.go", "tested reviewed"),
            // Everyday work owes nothing.
            ("src/author.rs", ""),
            ("src/button.tsx", ""),
            ("locales/billing.json", ""),
            ("tests/auth/test_login.py", ""),
            ("docs/billing.md", ""),
        ] {
            let found: Vec<String> = owed(&task, &[path]).into_iter().map(|(id, _)| id).collect();
            assert_eq!(found.join(" "), ids, "{}", path);
        }
    }

    #[test]
    fn a_weighty_change_is_tested_read_by_another_and_leaves_no_loose_end() {
        let home = Home::new("basics-review-");
        let repo = home.dir.path().join("repo");
        crate::testutil::repository(&repo);
        let project = crate::paths::Project::new(&repo);
        let mut task = tasks::create(&repo, Some(&repo), "Partial refund", "", "", None, true, &["x"], &[], &[], None).unwrap();
        task.session = "author".into();
        tasks::save(&mut task).unwrap();
        let verdict = |task: &Task, id: &str| {
            let found = tasks::evaluate(&repo, task, false).unwrap().into_iter().find(|item| item.id == id);
            found.map(|item| (item.status, item.detail)).unwrap_or_default()
        };
        let put = |path: &str, text: &str| {
            std::fs::create_dir_all(repo.join(path).parent().unwrap()).unwrap();
            std::fs::write(repo.join(path), text).unwrap();
        };
        put("src/refund.py", "def refund(): pass  # TODO round down\n");
        assert!(verdict(&task, "debt").1.contains("TODO round down"));
        let debt = tasks::debt(&task, "Round down", "a cent off now and then", "30d").unwrap();
        put("src/refund.py", &format!("def refund(): pass  # TODO({}) round down\n", debt.id));
        assert_eq!(verdict(&task, "debt").0, "");
        // The debt is paid when its marker is gone.
        let git = |args: &[&str]| assert_eq!(crate::util::git(&repo, args).0, 0, "{:?}", args);
        git(&["add", "-A"]);
        let paid = |id: &str| {
            let results = tasks::evaluate(&repo, &tasks::load(id).unwrap(), true).unwrap();
            results.into_iter().find(|item| item.id == "D2").unwrap().status
        };
        assert_eq!(paid(&debt.id), "fail");
        put("src/refund.py", "def refund(): pass\n");
        assert_eq!(paid(&debt.id), "pass");

        assert_eq!(verdict(&task, "tested").0, "fail");
        put("tests/test_refund.py", "def test_refund():\n    assert True\n");
        assert_eq!(verdict(&task, "tested").0, "pass");

        let shown = |task: &Task| {
            let detail = verdict(task, "reviewed").1;
            detail.split("--review ").nth(1).unwrap().split(' ').next().unwrap().to_string()
        };
        let digest = shown(&task);
        let said = |text: &str| crate::inbox::add(&project, text, "author", "prompt").unwrap().unwrap().id;
        assert!(review(&mut task, &project, "I read it", &digest, false).is_err(), "nobody but the author");
        assert!(review(&mut task, &project, &said("还没看"), &digest, false).is_err(), "not a yes");
        let yes = said("看过了，可以");
        assert!(review(&mut task, &project, &yes, "0000", false).is_err(), "another change");
        review(&mut task, &project, &yes, &digest, false).unwrap();
        assert_eq!(verdict(&task, "reviewed").0, "pass");
        put("tests/test_refund.py", "def test_refund():\n    assert 1\n");
        assert_eq!(verdict(&task, "reviewed").0, "pass", "a test is not what was read");
        put("src/refund.py", "def refund(): return 1\n");
        assert!(verdict(&task, "reviewed").1.contains("changed after it was read"));

        put("db/migrations/1_add.sql", "alter table t add c int;\n");
        assert!(verdict(&task, "tested").1.contains("unit test does not show"));
        tasks::prove(&project, &crate::evidence::CommandSpec::Shell("test -d .".into()), "integration", &task.id, None, &[]).unwrap();
        assert_eq!(verdict(&task, "tested").0, "pass");
    }

    #[test]
    fn a_basic_is_met_by_what_is_written_or_by_a_task_that_answers() {
        let _home = Home::new("basics-met-");
        let dir = crate::util::TempDir::new("basics-met-").unwrap();
        let new = |title: &str| tasks::create(dir.path(), Some(dir.path()), title, "", "", None, true, &["x"], &[], &[], Some(false)).unwrap();
        let mut task = new("ship refunds");
        task.layer = "system".into();
        tasks::save(&mut task).unwrap();
        let open = |task: &Task| owed(task, &["src/a.rs"]).into_iter().filter(|(_, status)| status == "fail").map(|(id, _)| id).collect::<Vec<_>>();
        assert_eq!(open(&task), ["scope", "tested", "reviewed", "rollback", "rollout", "decided", "observed"]);
        write(&task, "## Scope\nFor buyers; refunds settle within a day; no exchange orders.\n");
        write(&task, "## Rollback\nFlag `partial_refund` off; refunds already paid stay paid.\n");
        tasks::watch(&task, "refund complaints under 5 a day", "7d").unwrap();
        assert_eq!(open(&task), ["tested", "reviewed", "rollout", "decided"], "the placeholder of a section is not an answer");

        let mut incident = new("refunds fail");
        incident.severity = "incident".into();
        tasks::save(&mut incident).unwrap();
        write(&incident, "## Timeline\n16:02 errors start (metric)\n## Temporary changes\nnone\n");
        tasks::watch(&incident, "errors under 0.1%", "1d").unwrap();
        assert_eq!(open(&incident), ["aftermath"], "a look at the number does not own the cause");
        let mut cause = new("Root cause: refunds fail");
        tasks::relate(&mut cause, &incident.id).unwrap();
        assert_eq!(open(&incident), ["aftermath"], "an owner with no date is nobody's next week");
        crate::lifecycle::improve(&incident, "a refund is rehearsed on staging", "14d").unwrap();
        assert!(open(&incident).is_empty());
    }
}
