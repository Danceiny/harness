//! The basics good teams keep by habit, asked for by name when the work calls for them: how a change
//! is undone, who looks after the release, which teams agreed, what happens after an incident.
//!
//! Each is a generic Definition-of-Done item that appears only where it applies: from a layer upward
//! (`task` P5 … `company` P10, each keeping the ones below it), on a change that is hard to take back,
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

pub const MEASUREMENTS: &str = "## Measurements";

pub const FUNDAMENTALS: [Fundamental; 18] = [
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
        id: "measured",
        text: "What is said to be faster or cheaper was measured before and after",
        from: "",
        section: MEASUREMENTS,
        asks: "the numbers before and after, the command or source of each, the size of the input and the machine",
    },
    Fundamental {
        id: "tested",
        text: "A test that could have failed shows it",
        from: "module",
        section: "## Tests",
        asks: "what was run instead, or why none can show it (`harness judge test`)",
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
        asks: "what, by whom, and the option that lost (`harness judge option`)",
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
pub(crate) enum Weight {
    Data,
    Contract,
    Infrastructure,
    Sensitive,
    Core,
}

pub(crate) fn weight(path: &str, core: &[String]) -> Option<(Weight, String)> {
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
pub(crate) fn is_sample(path: &str) -> bool {
    let folders = ["test", "tests", "__tests__", "testdata", "fixtures", "example", "examples"];
    path.split('/').any(|part| folders.contains(&part.to_lowercase().as_str()))
}

/// Fetched or generated: nobody wrote it for this change.
pub(crate) fn is_made(path: &str) -> bool {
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

/// What in a change costs more than a revert when it is wrong.
pub fn weights(changed: &[String], core: &[String]) -> Vec<String> {
    changed.iter().filter_map(|path| weight(path, core)).map(|(_, why)| why).collect()
}

/// The changed file the project itself names as high-risk (`[risk.high]`), tests and prose left out.
fn risky(task: &Task, changed: &[String]) -> Option<String> {
    let read = |path: &&String| !is_prose(path) && !crate::loosened::is_test(path);
    crate::claims::projects(task).iter().find_map(|project| {
        let (_, high) = crate::contract::risk(project);
        let at = project.root.strip_prefix(&task.root).unwrap_or(std::path::Path::new("")).to_string_lossy().into_owned();
        let within = |path: &&String| if at.is_empty() { true } else { path.starts_with(&format!("{at}/")) };
        let hit = changed.iter().filter(read).filter(within).find(|path| high.covers(path[at.len()..].trim_start_matches('/')))?;
        Some(format!("{hit} is high-risk in this project"))
    })
}

/// The basics a layer asks for of this engineer.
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

/// What a reviewer reads, bound: the lines this task's own change adds and removes, file by file.
/// What the default branch brings into the checkout afterwards is not in it, and a file that was
/// not committed yet reads the same once it is (#407). `None` when git could not say.
fn digest(own_change: Option<&str>) -> String {
    crate::util::digest(own_change.unwrap_or_default(), 16)
}

/// Record that somebody other than the author read the change. `human`: this process is the human.
pub fn review(task: &mut Task, project: &crate::paths::Project, evidence: &str, given: &str, human: bool) -> crate::util::Result<()> {
    let root = std::path::PathBuf::from(&task.root);
    let evaluation = crate::tasks::own_evaluation(&root, task)?;
    if evaluation.0.is_some_and(|files| files.is_empty()) {
        crate::bail!("no commits authored by this task and no uncommitted changes: this task has no change of its own here, so there is nothing for somebody else to read");
    }
    let digest = digest(evaluation.1.as_deref());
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

/// The line names a task, and no task of this engineer has that id and is open.
fn nobody(line: &str) -> bool {
    static TASK: OnceLock<Regex> = OnceLock::new();
    static ELSE: OnceLock<Regex> = OnceLock::new();
    let named = TASK.get_or_init(|| Regex::new(r"\bT-[\w.-]*\w").expect("task ids"));
    let other = ELSE.get_or_init(|| Regex::new(r"#\d+|https?://|\b[A-Z][A-Z0-9]+-\d+\b").expect("issues"));
    !other.is_match(line)
        && named.is_match(line)
        && !named.find_iter(line).any(|id| crate::tasks::load(id.as_str()).is_ok_and(|task| crate::tasks::OPEN_STATES.contains(&task.state.as_str())))
}

/// Lines the change adds that leave something for later and name neither a task nor an issue.
fn unowned(task: &Task) -> Vec<String> {
    static MARK: OnceLock<Regex> = OnceLock::new();
    static OWNED: OnceLock<Regex> = OnceLock::new();
    let mark = MARK.get_or_init(|| Regex::new(r"(?:^|\s)(?://|#|/\*|\*|--|<!--|;).*?(?:\b(?:TODO|FIXME|HACK|XXX)\b|\bTEMPORARY\(|临时方案|临时处理)").expect("markers"));
    let owned = OWNED.get_or_init(|| Regex::new(r"\bT-[\w-]+|#\d+|https?://|\b[A-Z][A-Z0-9]+-\d+\b").expect("owners"));
    crate::loosened::added_lines(std::path::Path::new(&task.root), task, is_code)
        .into_iter()
        .filter(|(_, line)| mark.is_match(line) && !owned.is_match(line) || mark.is_match(line) && nobody(line))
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

pub(crate) fn is_prose(path: &str) -> bool {
    let name = path.to_lowercase();
    [".md", ".mdx", ".rst", ".adoc", ".txt"].iter().any(|end| name.ends_with(end))
        && !name.ends_with("requirements.txt")
        && !name.ends_with("cmakelists.txt")
}

pub fn is_incident(task: &Task) -> bool {
    task.severity == "incident"
}

/// The title says a defect is fixed, and not one of wording or layout; or the message it comes from reports one.
pub fn is_fix(task: &Task) -> bool {
    // What was left for later is described as it is: "a fixed sleep" fixes nothing.
    !task.title.starts_with(DEBT) && (says_fix(&task.title) || !task.defect.is_empty())
}

/// The same of any title: a task's, a commit's.
pub(crate) fn says_fix(title: &str) -> bool {
    static FIX: OnceLock<Regex> = OnceLock::new();
    let fix = FIX.get_or_init(|| Regex::new(r"(?i)\b(?:fix(?:es|ed|ing)?|bugs?|bugfix|hotfix|regression|defect)\b|修复|修\s*bug|缺陷|故障").expect("fix titles"));
    fix.is_match(title) && !says_small(title)
}

/// It is about wording or layout.
pub(crate) fn says_small(text: &str) -> bool {
    static SMALL: OnceLock<Regex> = OnceLock::new();
    SMALL.get_or_init(|| Regex::new(r"(?i)\b(?:typos?|wording|lint|format(?:ting)?|comments?|docs?|spelling|warnings?)\b|错别字|文案|注释|格式|排版").expect("small fix titles")).is_match(text)
}

/// What in the task says that something got faster or cheaper: its title, or a number in the handoff.
fn gain(task: &Task) -> Option<String> {
    static TITLE: OnceLock<Regex> = OnceLock::new();
    static NUMBER: OnceLock<Regex> = OnceLock::new();
    let title = TITLE.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)\bspeed(?:s|ing)?[ -]?up\b|\bfaster\b|\bperf(?:\(|:|ormance (?:improvement|fix|optimi))",
            r"|\b(?:reduc|cut|lower|improv|optimi[sz]|halv|shrink|decreas|less)\w*\b[^.;]{0,40}\b(?:latency|throughput|performance|memory|allocations?|cpu|(?:run|load|start(?:up)?|build|response|query)[ -]?times?)\b",
            r"|提速|加速|(?:更|变|加)快|(?:优化|提升|改善|提高)[^，。；]{0,12}(?:性能|速度|吞吐|内存|耗时|延迟|响应时间)|性能(?:优化|提升|改进)|(?:降低|减少|缩短)[^，。；]{0,12}(?:延迟|耗时|内存|响应时间|开销)"
        ))
        .expect("titles of a gain")
    });
    let number = NUMBER.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)\b\d+(?:\.\d+)?\s*(?:x|×|times|%|percent)\s*(?:faster|quicker|cheaper|smaller|less (?:memory|cpu|time)|lower latency)\b",
            r"|\b(?:faster|quicker|cheaper) by \d|快了?\s*\d+(?:\.\d+)?\s*(?:倍|%)|(?:延迟|耗时|内存|响应时间)[^，。；]{0,8}(?:降低|减少|缩短|下降)了?\s*\d+(?:\.\d+)?\s*%"
        ))
        .expect("a gain in numbers")
    });
    if title.is_match(&task.title) {
        return Some("the title promises a gain".to_string());
    }
    let text = std::fs::read_to_string(handoff::path_for(task)).ok()?;
    let line = text.lines().map(str::trim).filter(|line| !line.starts_with(['_', '#'])).find(|line| number.is_match(line))?;
    Some(format!("the handoff says \u{201c}{}\u{201d}", crate::util::one_line(line, 80)))
}

/// Two runs of one benchmark: on the commit the task began at, and on the tree as it stands. Or what is missing.
fn compared(task: &Task) -> Result<String, String> {
    static NAMED: OnceLock<Regex> = OnceLock::new();
    let named = NAMED.get_or_init(|| Regex::new(r"(?i)bench|perf\b|\bhyperfine\b|\bk6\b|\bwrk\b|\bvegeta\b|\blocust\b|\bload[ -]?test|基准|压测|性能").expect("benchmarks"));
    let how = "`harness prove --label bench -- <command>`, once without the change (`git stash`) and once with it";
    let mut why = format!("no benchmark is on record: {how}");
    for project in crate::claims::projects(task) {
        let base = crate::tasks::change_base(&project.root, task);
        let runs: Vec<crate::evidence::Evidence> = crate::evidence::entries(&project, 0, &task.id)
            .iter()
            .filter_map(|row| crate::evidence::load(&project, row.get("id")?.as_str()?).ok())
            .filter(|run| run.exit_code == 0 && !run.timed_out && named.is_match(&format!("{} {}", run.label, run.command)))
            .collect();
        if runs.is_empty() {
            continue;
        }
        let before: Vec<_> = runs.iter().filter(|run| run.dirty == Some(false) && !base.is_empty() && run.head == base).collect();
        let after: Vec<_> = runs.iter().filter(|run| (run.head != base || run.dirty != Some(false)) && crate::claims::stale(run, &project).is_none()).collect();
        why = match (before.last(), after.last()) {
            (None, _) => format!("no benchmark ran on the commit the task began at: {how}"),
            (_, None) => format!("no benchmark ran on the tree as it stands: {how}"),
            (Some(one), Some(other)) => {
                let pair = after.iter().rev().find_map(|after| Some((before.iter().rev().find(|before| before.command == after.command && before.platform == after.platform)?, after)));
                if let Some((before, after)) = pair {
                    return Ok(format!(
                        "`{}` before: {} ({:.2}s), after: {} ({:.2}s), on {}",
                        crate::util::one_line(&after.command, 60), before.id, before.duration_s, after.id, after.duration_s, after.platform
                    ));
                }
                format!("{} and {} cannot be compared: the command and the machine have to be the same", one.id, other.id)
            }
        };
    }
    Err(why)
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
        if paths.is_empty() || (!runs && matches!(known.id, "scope" | "rollout" | "rollback" | "observed" | "adoption" | "tested" | "accepted" | "versions")) {
            return None;
        }
    }
    if known.id == "reproduced" {
        let code = changed.as_ref().is_some_and(|paths| paths.iter().any(|path| !is_prose(path)));
        return (code && is_fix(task)).then(|| if task.defect.is_empty() { "this fixes a defect".to_string() } else { format!("{} reports a defect", task.defect) });
    }
    if known.id == "measured" {
        return changed.iter().flatten().any(|path| !is_prose(path)).then(|| gain(task)).flatten();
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

/// The verdict on the one basic that asks for somebody else: what this task wrote itself, and
/// whether somebody other than its author read it.
///
/// The change it is about is the task's own (#407): what this checkout holds that the default
/// branch does not, and what the task has not committed yet. A checkout that only took in the
/// default branch's work has nothing of the task's own for anybody to read, and the item says so
/// instead of holding the task open on code it never wrote.
fn reviewed(task: &Task, changed: &Option<Vec<String>>, own: &Option<Vec<String>>, own_change: Option<&str>, core: &[String], position: Option<&Position>) -> Option<ItemResult> {
    let known = FUNDAMENTALS.iter().find(|known| known.id == "reviewed")?;
    let item = |status: &str, detail: String| ItemResult {
        id: known.id.to_string(),
        text: known.text.to_string(),
        source: "generic".to_string(),
        status: status.to_string(),
        detail,
        ..Default::default()
    };
    // Nothing changed in this checkout at all: the item is not asked of it.
    if changed.as_ref().is_some_and(|paths| paths.is_empty()) {
        return None;
    }
    // Nothing of this task's own. What the checkout holds came from elsewhere.
    if own.as_ref().is_some_and(|paths| paths.is_empty()) {
        let holds = match crate::tasks::own_upstream(std::path::Path::new(&task.root)) {
            Some(reference) => format!("no commit that `{reference}` does not have"),
            None => "nothing since it began".to_string(),
        };
        return Some(item(
            "skip",
            format!(
                "no commits authored by this task and a clean tree: this checkout holds {holds}. \
                 Nothing of this task's own to read — what is in it came from elsewhere, so there is nothing for somebody else to review"
            ),
        ));
    }
    let files = own.clone().unwrap_or_default();
    // Prose alone is not read by anybody.
    if own.is_some() && files.iter().all(|path| is_prose(path)) {
        return None;
    }
    let weights: Vec<(Weight, String)> = files.iter().filter_map(|path| weight(path, core)).collect();
    let why = match (weights.first(), own.as_ref().and_then(|paths| risky(task, paths))) {
        (Some((_, why)), _) => why.clone(),
        (None, Some(why)) => why,
        (None, None) => {
            let from = asked_from(position, known.id, known.from);
            if from.is_empty() || layer_rank(&task.layer)? < layer_rank(from)? {
                return None;
            }
            format!("asked from {} up", layer_code(from))
        }
    };
    let digest = digest(own_change);
    Some(match task.change_review.as_ref().filter(|seen| seen.digest == digest) {
        Some(seen) => item("pass", format!("read: {}", crate::util::one_line(&seen.evidence, 140))),
        None => item(
            "fail",
            format!(
                "{}{}. A separate agent session reads the diff (`harness review -t {}` puts the facts on one page), or the human says yes in the chat (name the message, M-…) or in their own terminal. \
                 Each finding becomes an item, `harness dod add \"<finding>\" -t {}`; when none is open: `harness dod attest reviewed -t {} --review {} --evidence \"<what was read and looked for, or M-…>\"",
                why,
                if task.change_review.is_some() { ", and it changed after it was read" } else { "" },
                task.id,
                task.id,
                task.id,
                digest
            ),
        ),
    })
}

/// The basics this task owes, each with its verdict.
pub fn results(task: &Task, changed: &Option<Vec<String>>, own: &Option<Vec<String>>, own_change: Option<&str>, others: &[Task], core: &[String], position: Option<&Position>) -> Vec<ItemResult> {
    let mut found = Vec::new();
    let release = changed.as_ref().and_then(|changed| release(task, changed));
    for known in &FUNDAMENTALS {
        if known.id == "reviewed" {
            found.extend(reviewed(task, changed, own, own_change, core, position));
            continue;
        }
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
            "measured" if !written => match compared(task) {
                Ok(runs) => (true, runs),
                Err(missing) => (false, format!("{why}, and {missing}; or add `{}` to the handoff — {}", known.section, known.asks)),
            },
            "debt" => (false, format!(
                "left for later with no open task that owns it: {}. Finish it, or `harness task debt \"<what>\" --cost \"<what it costs meanwhile>\" --in 30d` and put the task's id in the comment",
                crate::util::one_line(&why, 400)
            )),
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
                None => match crate::bets::of_task(&task.id).first() {
                    Some(bet) => (true, format!("written down in {}", bet.id)),
                    None => (false, format!("{}: add `{}` to the handoff — {}", why, known.section, known.asks)),
                },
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
        let changed: Option<Vec<String>> = Some(changed.iter().map(|path| path.to_string()).collect());
        results(task, &changed, &changed, None, &tasks::all_tasks().unwrap(), &["src/trade/**".to_string()], None)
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
            ("company", "scope tested reviewed rollback rollout decided observed agreed adoption worth"),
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
    fn a_gain_is_measured_with_one_command_before_and_after() {
        let home = Home::new("basics-gain-");
        let (repo, task) = begun(&home, "gain", &[("src/list.py", "slow\n")]);
        let titled = |title: &str| Task { title: title.to_string(), ..task.clone() };
        for (title, asked) in [
            ("Speed up the order list", true), ("Cut the memory of the importer", true), ("perf: batch the lookups", true),
            ("优化订单列表的查询性能", true), ("缩短启动耗时", true),
            ("Show the latency on the dashboard", false), ("Improve the wording", false), ("优化文案", false), ("Add a performance page", false),
        ] {
            assert_eq!(owed(&titled(title), &["src/list.py"]).iter().any(|(id, _)| id == "measured"), asked, "{title}");
        }
        assert!(owed(&titled("Speed up the guide"), &["guide.md"]).is_empty(), "prose is not timed");
        let task = titled("Speed up the order list");
        let detail = || {
            let changed = Some(vec!["src/list.py".to_string()]);
            let found = results(&task, &changed, &changed, None, &[], &[], None).into_iter().find(|item| item.id == "measured").unwrap();
            (found.status, found.detail)
        };
        let project = crate::paths::Project::new(&repo);
        let prove = |command: &str, label: &str| tasks::prove(&project, &crate::evidence::CommandSpec::Shell(command.into()), label, &task.id, None, &[]).unwrap();
        assert!(detail().1.contains("no benchmark is on record"));
        prove("test -d src", "unit");
        assert!(detail().1.contains("no benchmark is on record"), "a test is no benchmark");
        let before = prove("cat src/list.py", "bench");
        assert!(detail().1.contains("no benchmark ran on the tree as it stands"), "{:?}", detail());
        put(&repo, &[("src/list.py", "fast\n")]);
        std::thread::sleep(std::time::Duration::from_millis(20));
        prove("cat src/list.py | head -1", "bench");
        assert!(detail().1.contains("cannot be compared"), "{:?}", detail());
        let after = prove("cat src/list.py", "bench");
        let (status, said) = detail();
        assert!(status == "pass" && said.contains(&before.id) && said.contains(&after.id), "{said}");
        std::thread::sleep(std::time::Duration::from_millis(20));
        put(&repo, &[("src/list.py", "faster\n")]);
        assert_eq!(detail().0, "fail", "the tree moved on");
        write(&task, "## Measurements\np99 from 900 ms to 210 ms in production, 40k orders\n");
        assert_eq!(detail().0, "pass");
    }

    #[test]
    fn a_number_in_the_handoff_is_a_gain_to_measure() {
        let home = Home::new("basics-gain-said-");
        let (_, task) = begun(&home, "Batch the lookups", &[("src/list.py", "slow\n")]);
        let ids = || owed(&task, &["src/list.py"]).into_iter().map(|(id, _)| id).collect::<Vec<_>>();
        assert!(ids().is_empty());
        write(&task, "## Notes\nThe list endpoint is 3x faster now.\n");
        assert_eq!(ids(), ["measured"]);
    }

    #[test]
    fn a_path_the_project_calls_high_risk_is_read_by_another() {
        let home = Home::new("basics-risky-");
        let contract = "[project]\nid = \"demo\"\n[gates]\nverify = \"true\"\n[risk.high]\npath = \"engine/**\"\nrun = \"true\"\n";
        let (_, task) = begun(&home, "risky", &[(".harness/project.toml", contract)]);
        for (path, ids) in [("engine/run.py", &["reviewed"][..]), ("engine/tests/test_run.py", &[]), ("engine/README.md", &[]), ("web/a.py", &[])] {
            assert_eq!(owed(&task, &[path]).into_iter().map(|(id, _)| id).collect::<Vec<_>>(), ids, "{path}");
        }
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
        // Many people set this, and it is what broke the debt walk: with it, `git grep --untracked`
        // exits 128 unless the walk says `--no-recurse-submodules`. Set here so the case holds
        // wherever it runs, not only on a machine whose own config says it.
        assert_eq!(crate::util::git(&repo, &["config", "submodule.recurse", "true"]).0, 0);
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
        let debt = tasks::debt(&task, "Round down", "30d", crate::debt::Debt { cost: "a cent off now and then".into(), ..Default::default() }).unwrap();
        // An id that no task has is not an owner.
        put("src/refund.py", "def refund(): pass  # TODO(T-20260101-nobody) round down\n");
        assert!(verdict(&task, "debt").1.contains("T-20260101-nobody"));
        put("src/refund.py", "def refund(): pass  # TEMPORARY(until 2026-03-01): round down\n");
        assert!(verdict(&task, "debt").1.contains("TEMPORARY"));
        put("src/refund.py", &format!("def refund(): pass  # TODO({}) round down\n", debt.id));
        assert_eq!(verdict(&task, "debt").0, "");
        // The debt is paid when a commit took its marker out.
        let git = |args: &[&str]| {
            let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"];
            assert_eq!(crate::util::git(&repo, &[&who[..], args].concat()).0, 0, "{:?}", args);
        };
        git(&["add", "-A"]);
        git(&["commit", "-qm", "refund"]);
        let paid = |id: &str| {
            let results = tasks::evaluate(&repo, &tasks::load(id).unwrap(), true).unwrap();
            results.into_iter().find(|item| item.id == "repaid").unwrap().status
        };
        assert_eq!(paid(&debt.id), "fail");
        put("src/refund.py", "def refund(): pass\n");
        assert_eq!(paid(&debt.id), "fail");
        git(&["commit", "-qam", "round"]);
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

    /// A git that says what it did.
    fn git(dir: &std::path::Path, args: &[&str]) -> String {
        let (code, out, err) = crate::util::git(dir, args);
        assert_eq!(code, 0, "git {:?} in {}: {}", args, dir.display(), err.trim());
        out
    }

    /// A checkout with a remote behind it, and a second clone of the same remote: the shape of a
    /// task that keeps itself current with the default branch.
    fn with_origin(home: &Home, name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let seed = home.dir.path().join(format!("{name}-seed"));
        let origin = home.dir.path().join(format!("{name}-origin.git"));
        let mine = home.dir.path().join(format!("{name}-mine"));
        let theirs = home.dir.path().join(format!("{name}-theirs"));
        std::fs::create_dir_all(&seed).unwrap();
        git(&seed, &["init", "-q", "-b", "main"]);
        put(&seed, &[("README.md", "the project\n"), ("src/auth.rs", "fn auth() {\n    check();\n}\n")]);
        git(&seed, &["add", "-A"]);
        git(&seed, &["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "first"]);
        git(&seed, &["clone", "-q", "--bare", ".", origin.to_str().unwrap()]);
        git(&seed, &["clone", "-q", origin.to_str().unwrap(), mine.to_str().unwrap()]);
        git(&seed, &["clone", "-q", origin.to_str().unwrap(), theirs.to_str().unwrap()]);
        (mine, theirs)
    }

    fn commit(dir: &std::path::Path, message: &str) {
        git(dir, &["add", "-A"]);
        git(dir, &["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "commit", "-qm", message]);
    }

    /// The default branch moves on, and this checkout takes it in: what the gate asks for each
    /// time main moves.
    fn current(mine: &std::path::Path, theirs: &std::path::Path, files: &[(&str, &str)]) {
        put(theirs, files);
        commit(theirs, "theirs");
        git(theirs, &["push", "-q", "origin", "main"]);
        git(mine, &["fetch", "-q", "origin"]);
        git(mine, &["-c", "user.name=t", "-c", "user.email=t@example.invalid", "merge", "-q", "--no-edit", "origin/main"]);
    }

    /// #407: the `reviewed` item is about the change the task wrote itself. A checkout that only
    /// took in the default branch's work has nothing of the task's own for anybody to read, and
    /// the item says so instead of holding the task open.
    #[test]
    fn a_task_that_wrote_nothing_is_not_held_by_the_reviewed_item() {
        let home = Home::new("basics-own-");
        let (mine, theirs) = with_origin(&home, "basics-own");
        let mut task = tasks::create(&mine, Some(&mine), "Measure the thing", "", "", None, true, &["x"], &[], &[], Some(false)).unwrap();
        current(&mine, &theirs, &[("src/ledger.rs", "fn ledger() {}\n")]);
        assert_eq!(git(&mine, &["rev-list", "--count", "origin/main..HEAD"]).trim(), "0", "the task's own range is empty");
        assert!(git(&mine, &["status", "--porcelain"]).trim().is_empty(), "the tree is clean");

        let changed = tasks::changed_files(&mine, &task).unwrap();
        let own = tasks::own_files(&mine, &task).unwrap();
        assert!(changed.as_ref().is_some_and(|files| files.contains(&"src/ledger.rs".to_string())), "the checkout holds the default branch's work: {changed:?}");
        assert!(own.as_ref().is_some_and(|files| files.is_empty()), "none of it is this task's own: {own:?}");

        let own_change = tasks::own_change(&mine, &task).ok().flatten();
        let found = results(&task, &changed, &own, own_change.as_deref(), &[], &[], None);
        let reviewed = found.iter().find(|item| item.id == "reviewed").expect("the item is answered");
        assert_eq!(reviewed.status, "skip", "{}", reviewed.detail);
        assert!(reviewed.detail.contains("no commits authored by this task and a clean tree"), "{}", reviewed.detail);
        // There is nothing to attest either: the item does not ask for a review that did not happen.
        let project = crate::paths::Project::new(&mine);
        let refused = review(&mut task, &project, "I read it", "0000", false).unwrap_err().to_string();
        assert!(refused.contains("no commits authored by this task and no uncommitted changes"), "{refused}");
    }

    /// The item keeps its teeth: a task that changed a path that handles money or access is asked
    /// for somebody else's reading, and what is read is its own change.
    #[test]
    fn a_task_that_changed_a_sensitive_path_is_still_asked_for_a_review() {
        let home = Home::new("basics-own-auth-");
        let (mine, theirs) = with_origin(&home, "basics-own-auth");
        let task = tasks::create(&mine, Some(&mine), "Touch the money path", "", "", None, true, &["x"], &[], &[], Some(false)).unwrap();
        put(&mine, &[("src/auth.rs", "fn auth() {\n    check();\n}\n\nfn session() {}\n")]);
        commit(&mine, "mine");
        let changed = tasks::changed_files(&mine, &task).unwrap();
        let own = tasks::own_files(&mine, &task).unwrap();
        assert!(own.as_ref().is_some_and(|files| files.contains(&"src/auth.rs".to_string())), "{own:?}");
        let own_change = tasks::own_change(&mine, &task).ok().flatten();
        let found = results(&task, &changed, &own, own_change.as_deref(), &[], &[], None);
        let reviewed = found.iter().find(|item| item.id == "reviewed").expect("the item is asked");
        assert_eq!(reviewed.status, "fail", "{}", reviewed.detail);
        assert!(reviewed.detail.contains("handles money or access"), "{}", reviewed.detail);
        // The digest names what is to be read.
        let digest = |task: &Task| {
            let changed = tasks::changed_files(&mine, task).unwrap();
            let own = tasks::own_files(&mine, task).unwrap();
            let own_change = tasks::own_change(&mine, task).ok().flatten();
            let found = results(task, &changed, &own, own_change.as_deref(), &[], &[], None);
            let reviewed = found.into_iter().find(|item| item.id == "reviewed").expect("asked");
            (reviewed.status, reviewed.detail)
        };
        let (status, detail) = digest(&task);
        assert_eq!(status, "fail", "{detail}");
        assert!(detail.contains("--review "), "{detail}");
    }

    /// A task that committed on the default branch itself and pushed is still asked for a review of
    /// what it wrote: the default branch holding the commit does not make it somebody else's work.
    /// And pushing it does not change the digest the reviewer signs.
    #[test]
    fn a_task_that_committed_on_the_default_branch_is_still_asked_for_a_review() {
        let home = Home::new("basics-own-main-");
        let (mine, _theirs) = with_origin(&home, "basics-own-main");
        let task = tasks::create(&mine, Some(&mine), "Touch the money path", "", "", None, true, &["x"], &[], &[], Some(false)).unwrap();
        put(&mine, &[("src/auth.rs", "fn auth() {\n    check();\n    log();\n}\n")]);
        commit(&mine, "mine");
        let verdict = |task: &Task| {
            let changed = tasks::changed_files(&mine, task).unwrap();
            let own = tasks::own_files(&mine, task).unwrap();
            let own_change = tasks::own_change(&mine, task).ok().flatten();
            let found = results(task, &changed, &own, own_change.as_deref(), &[], &[], None);
            found.into_iter().find(|item| item.id == "reviewed").expect("asked")
        };
        let before = verdict(&task);
        assert_eq!(before.status, "fail", "{}", before.detail);
        assert!(before.detail.contains("handles money or access"), "{}", before.detail);
        let digest = |item: &ItemResult| item.detail.split("--review ").nth(1).unwrap().split(' ').next().unwrap().to_string();
        let signed = digest(&before);

        // Pushed onto the default branch: now origin/main holds the commit, and the task's own
        // range ahead of it is empty. The change is still the task's own.
        git(&mine, &["push", "-q", "origin", "main"]);
        assert_eq!(git(&mine, &["rev-list", "--count", "origin/main..HEAD"]).trim(), "0");
        let after = verdict(&task);
        assert_eq!(after.status, "fail", "{}", after.detail);
        assert!(after.detail.contains("handles money or access"), "{}", after.detail);
        assert_eq!(digest(&after), signed, "pushing did not change what is to be read");
    }

    /// A task with no commit of its own stays skipped when another checkout fast-forwards the
    /// default branch into this one — and its answer is still the same clear skip.
    #[test]
    fn a_fast_forward_of_the_default_branch_keeps_a_task_with_no_work_skipped() {
        let home = Home::new("basics-own-ff-");
        let (mine, theirs) = with_origin(&home, "basics-own-ff");
        let task = tasks::create(&mine, Some(&mine), "Measure the thing", "", "", None, true, &["x"], &[], &[], Some(false)).unwrap();
        git(mine.as_path(), &["-c", "user.name=t", "-c", "user.email=t@example.invalid", "merge", "-q", "--ff-only", "origin/main"]);
        put(&theirs, &[("src/ledger.rs", "fn ledger() {}\n")]);
        commit(&theirs, "theirs");
        git(&theirs, &["push", "-q", "origin", "main"]);
        git(&mine, &["fetch", "-q", "origin"]);
        git(mine.as_path(), &["-c", "user.name=t", "-c", "user.email=t@example.invalid", "merge", "-q", "--ff-only", "origin/main"]);
        assert_eq!(git(&mine, &["rev-list", "--count", "origin/main..HEAD"]).trim(), "0");
        assert!(git(&mine, &["status", "--porcelain"]).trim().is_empty());
        let own = tasks::own_files(&mine, &task).unwrap();
        assert!(own.as_ref().is_some_and(|files| files.is_empty()), "{own:?}");
        let changed = tasks::changed_files(&mine, &task).unwrap();
        let own_change = tasks::own_change(&mine, &task).ok().flatten();
        let found = results(&task, &changed, &own, own_change.as_deref(), &[], &[], None);
        let reviewed = found.iter().find(|item| item.id == "reviewed").expect("answered");
        assert_eq!(reviewed.status, "skip", "{}", reviewed.detail);
        assert!(reviewed.detail.contains("no commits authored by this task and a clean tree"), "{}", reviewed.detail);
    }

    /// The default branch moving does not change the verdict: what is read is this task's change,
    /// not what the checkout happens to hold (#407).
    #[test]
    fn the_default_branch_moving_does_not_change_the_verdict() {
        let home = Home::new("basics-own-move-");
        let (mine, theirs) = with_origin(&home, "basics-own-move");
        let task = tasks::create(&mine, Some(&mine), "Touch the money path", "", "", None, true, &["x"], &[], &[], Some(false)).unwrap();
        put(&mine, &[("src/auth.rs", "fn auth() {\n    check();\n}\n\nfn session() {}\n")]);
        commit(&mine, "mine");
        let digest = |task: &Task| {
            let changed = tasks::changed_files(&mine, task).unwrap();
            let own = tasks::own_files(&mine, task).unwrap();
            let own_change = tasks::own_change(&mine, task).ok().flatten();
            let found = results(task, &changed, &own, own_change.as_deref(), &[], &[], None);
            let reviewed = found.into_iter().find(|item| item.id == "reviewed").expect("asked");
            (reviewed.status, reviewed.detail)
        };
        let (status, detail) = digest(&task);
        assert_eq!(status, "fail", "{detail}");
        let before = detail.split("--review ").nth(1).unwrap().split(' ').next().unwrap().to_string();

        // Somebody else moves the default branch on, touching the same file, and this checkout
        // takes it in.
        current(&mine, &theirs, &[("src/auth.rs", "fn auth() {\n    check();\n    log();\n}\n")]);

        let (status, detail) = digest(&task);
        assert_eq!(status, "fail", "{detail}");
        let after = detail.split("--review ").nth(1).unwrap().split(' ').next().unwrap().to_string();
        assert_eq!(before, after, "the default branch moved: the change to read did not");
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
