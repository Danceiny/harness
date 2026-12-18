//! Learned once, then it is a tool.
//!
//! In the task this module was born from, every new session — and every change of tool — learned the
//! repository's toolchain again: a compiler version that did not fit the test framework, link-name
//! flags, an old RPC compiler built from source, repair scripts for module metadata. Each discovery
//! was written down as a note, and the next reader paid for it again.
//!
//! A note is read by a model and re-interpreted; a tool is run. So what is learned about a repository
//! becomes a manifest in the repository — [`MANIFEST`]: the toolchains it needs and their versions,
//! and timed steps for setup, build, test and deploy. From the manifest harness generates and
//! maintains the whole set under [`SCRIPTS`] (via [`toolgen`]): one plain-`sh` script per step — the
//! application, which any agent, a person or CI runs with nothing but a shell and the repository's own
//! tooling — and one skill per step, what an agent reads when it must judge. The set is reviewed and
//! versioned with the code it serves, and it runs the same way every time.
//!
//! The other half of the rule is about keeping it true. When a command fails and later passes on the
//! same commit, what changed was the machine, not the code: somebody fixed the environment by hand.
//! That fix belongs in the tool — [`hand_fixes`] finds every such pair for a task, [`learn`] turns
//! one into a step and generates again, and [`problems`] asks for a change under the tool since the
//! failing run, or a note that says it was the code after all.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::bail;
use crate::evidence;
use crate::journal;
use crate::paths::Project;
use crate::tasks::{self, Task};
use crate::toolgen;
use crate::util::{self, HarnessError, Result};

/// The tool's manifest, at the root of the repository.
pub const MANIFEST: &str = ".harness/tools.toml";

/// The scripts a step can run; what was learned the hard way lives here, as code.
pub const SCRIPTS: &str = ".harness/tools";

/// The steps every tool names, in the order a reader expects them; the gate runs up to `test`.
pub const STEPS: [&str; 4] = ["setup", "build", "test", "deploy"];

/// How long a toolchain's check may take.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);

/// One thing the repository needs installed before anything runs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Toolchain {
    pub name: String,
    /// A version constraint: `>=1.27`, `1.27` (that prefix), `=1.27.3`.
    pub need: String,
    /// The command whose output says the version; empty is `<name> --version`.
    pub check: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

/// One step of the tool: a command, how long it may take, and what runs before it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    pub name: String,
    pub run: String,
    /// `10m`, `90s`, `1h`; empty is no limit.
    pub timeout: Option<String>,
    pub after: Vec<String>,
    /// When this passes, the step is skipped: the machine is already satisfied.
    pub check: Option<String>,
    /// Why the step is in the tool; a learned one says what it fixes.
    pub why: Option<String>,
    /// The two evidence ids — the failed run and the passing one that followed, on one commit —
    /// that showed the need for a learned step.
    pub learned_from: Vec<String>,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub version: u32,
    #[serde(rename = "toolchain")]
    pub toolchains: Vec<Toolchain>,
    #[serde(rename = "step")]
    pub steps: Vec<Step>,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Manifest {
    /// Parse the manifest's text.
    pub fn parse(text: &str) -> Result<Manifest> {
        let manifest: Manifest = toml::from_str(text)
            .map_err(|error| HarnessError::new(format!("{MANIFEST}: {error}")))?;
        if manifest.version != 1 {
            bail!(
                "{MANIFEST}: version {} is not one this harness reads (it reads 1)",
                manifest.version
            );
        }
        for step in &manifest.steps {
            if step.name.is_empty() || step.run.is_empty() {
                bail!("{MANIFEST}: a step has a name and a command to run; one of them has not");
            }
            if step
                .timeout
                .as_deref()
                .is_some_and(|limit| seconds(limit).is_none())
            {
                bail!(
                    "{MANIFEST}: step {}: {:?} is not a time limit (10m, 90s, 1h)",
                    step.name,
                    step.timeout
                );
            }
        }
        manifest.ordered()?;
        Ok(manifest)
    }

    /// The manifest of the repository at `root`, when it has one.
    pub fn load(root: &Path) -> Result<Option<Manifest>> {
        let path = root.join(MANIFEST);
        if !path.is_file() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(&path)
            .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
        Self::parse(&text).map(Some)
    }

    pub fn step(&self, name: &str) -> Option<&Step> {
        self.steps.iter().find(|step| step.name == name)
    }

    /// The step by name, for change: `learn` wires a new step into the step it serves.
    pub fn step_mut(&mut self, name: &str) -> Option<&mut Step> {
        self.steps.iter_mut().find(|step| step.name == name)
    }

    /// The steps in the order they may run: what a step names in `after` comes first. A step that
    /// waits for itself, directly or through others, is refused.
    pub fn ordered(&self) -> Result<Vec<&Step>> {
        let mut named: BTreeMap<&str, &Step> = BTreeMap::new();
        for step in &self.steps {
            if named.insert(step.name.as_str(), step).is_some() {
                bail!("{MANIFEST}: step {} is named twice", step.name);
            }
        }
        for step in &self.steps {
            let unknown: Vec<&str> = step
                .after
                .iter()
                .map(String::as_str)
                .filter(|other| !named.contains_key(*other))
                .collect();
            if !unknown.is_empty() {
                bail!(
                    "{MANIFEST}: step {} runs after {}, which the tool does not have",
                    step.name,
                    unknown.join(", ")
                );
            }
        }
        // Steps that become ready together run in the order a reader expects: setup, build, test,
        // deploy; a step of another name keeps its place in the file.
        let rank = |name: &str| {
            STEPS
                .iter()
                .position(|known| *known == name)
                .unwrap_or(STEPS.len())
        };
        let mut out: Vec<&Step> = Vec::new();
        let mut done: Vec<&str> = Vec::new();
        while out.len() < self.steps.len() {
            let ready_from = done.clone();
            let mut ready: Vec<&Step> = self
                .steps
                .iter()
                .filter(|step| {
                    !done.contains(&step.name.as_str())
                        && step
                            .after
                            .iter()
                            .all(|other| ready_from.contains(&other.as_str()))
                })
                .collect();
            if ready.is_empty() {
                let waiting: Vec<&str> = self
                    .steps
                    .iter()
                    .map(|step| step.name.as_str())
                    .filter(|name| !done.contains(name))
                    .collect();
                bail!(
                    "{MANIFEST}: steps {} wait for one another",
                    waiting.join(", ")
                );
            }
            ready.sort_by_key(|step| rank(&step.name));
            for step in ready {
                done.push(step.name.as_str());
                out.push(step);
            }
        }
        Ok(out)
    }

    /// What the gate runs, in order: every step up to and including `test`, and whatever they name
    /// in `after`. A tool without a `test` step verifies nothing.
    pub fn gate(&self) -> Result<Vec<&Step>> {
        if self.step("test").is_none() {
            return Ok(Vec::new());
        }
        let mut wanted = vec!["test"];
        let mut index = 0;
        while index < wanted.len() {
            for other in &self.step(wanted[index]).expect("named above").after {
                if !wanted.contains(&other.as_str()) {
                    wanted.push(other.as_str());
                }
            }
            index += 1;
        }
        Ok(self
            .ordered()?
            .into_iter()
            .filter(|step| wanted.contains(&step.name.as_str()))
            .collect())
    }

    /// What is wrong with this machine for this tool, in the order to fix it: a toolchain whose
    /// version is outside what the tool needs, or whose check did not run.
    pub fn environment_problems(&self) -> Vec<String> {
        self.toolchains
            .iter()
            .filter_map(|toolchain| toolchain_problem(toolchain))
            .collect()
    }
}

/// `10m`, `90s`, `1h`, `1h30m`, a bare number of seconds, or `2.5`.
fn seconds(limit: &str) -> Option<f64> {
    let text = limit.trim();
    if text.is_empty() {
        return None;
    }
    if let Ok(plain) = text.parse::<f64>() {
        return (plain > 0.0).then_some(plain);
    }
    let mut total = 0.0;
    let mut digits = String::new();
    for ch in text.chars() {
        match ch {
            '0'..='9' | '.' => digits.push(ch),
            's' | 'm' | 'h' => {
                let number: f64 = digits.parse().ok()?;
                total += number
                    * match ch {
                        's' => 1.0,
                        'm' => 60.0,
                        _ => 3600.0,
                    };
                digits.clear();
            }
            _ => return None,
        }
    }
    (digits.is_empty() && total > 0.0).then_some(total)
}

/// The first version in a command's output: three numbers at most, as `go1.27.3` and `v1.27` print them.
pub fn version_in(text: &str) -> Option<(u64, u64, u64)> {
    let mut digits = String::new();
    let mut parts: Vec<u64> = Vec::new();
    for ch in text.chars().chain(std::iter::once(' ')) {
        if ch.is_ascii_digit() {
            digits.push(ch);
            continue;
        }
        if digits.is_empty() {
            continue;
        }
        parts.push(digits.parse().unwrap_or(0));
        digits.clear();
        if ch != '.' || parts.len() == 3 {
            break;
        }
    }
    (!parts.is_empty()).then(|| {
        (
            parts[0],
            *parts.get(1).unwrap_or(&0),
            *parts.get(2).unwrap_or(&0),
        )
    })
}

/// Whether a version is what a constraint needs.
pub fn satisfies(have: (u64, u64, u64), need: &str) -> bool {
    let need = need.trim();
    if need.is_empty() {
        return true;
    }
    let (at_least, rest) = match need
        .split_once(char::is_whitespace)
        .map_or(need, |(head, _)| head)
    {
        trimmed => match trimmed.strip_prefix(">=") {
            Some(rest) => (true, rest),
            None => (false, trimmed.strip_prefix('=').unwrap_or(trimmed)),
        },
    };
    let Some(want) = version_in(rest) else {
        return true; // a constraint that names no version constrains nothing
    };
    let given: Vec<u64> = rest
        .split('.')
        .filter_map(|part| part.parse().ok())
        .collect();
    let same_prefix = have.0 == want.0
        && (given.len() < 2 || have.1 == want.1)
        && (given.len() < 3 || have.2 == want.2);
    if at_least {
        have >= want
    } else {
        same_prefix
    }
}

/// Why this machine cannot run the tool for one toolchain, or None when it can.
fn toolchain_problem(toolchain: &Toolchain) -> Option<String> {
    let check = if toolchain.check.trim().is_empty() {
        format!("{} --version", toolchain.name)
    } else {
        toolchain.check.clone()
    };
    let (code, out, _) = util::capture(
        &util::strings(&["sh", "-c", &check]),
        &std::env::temp_dir(),
        CHECK_TIMEOUT,
        &[],
    );
    if code != 0 {
        return Some(format!(
            "{}: `{}` did not run (exit code {code}) — install it, or write a `setup` step that does",
            toolchain.name, check
        ));
    }
    let Some(have) = version_in(&out) else {
        return Some(format!(
            "{}: `{}` printed no version — say in `check` the command that does",
            toolchain.name, check
        ));
    };
    if !satisfies(have, &toolchain.need) {
        return Some(format!(
            "{}: this machine has {}.{}.{}, the tool needs {}",
            toolchain.name, have.0, have.1, have.2, toolchain.need
        ));
    }
    None
}

/// The line a brief carries: the tool this repository has, and whether this machine can run it.
pub fn line(root: &Path) -> Result<String> {
    let Some(tool) = Manifest::load(root)? else {
        return Ok(format!(
            "Tool: this repository has none yet. `harness bootstrap` says how it builds, tests and deploys; `harness bootstrap --write` puts that in `{MANIFEST}`. What you learn the hard way goes in as a step, never into a note."
        ));
    };
    let names: Vec<&str> = tool
        .ordered()?
        .iter()
        .map(|step| step.name.as_str())
        .collect();
    let needs: Vec<String> = tool
        .toolchains
        .iter()
        .map(|toolchain| {
            if toolchain.need.is_empty() {
                toolchain.name.clone()
            } else {
                format!("{} {}", toolchain.name, toolchain.need)
            }
        })
        .collect();
    let mut text = format!("Tool: `{MANIFEST}` — {}.", names.join(", "));
    if !needs.is_empty() {
        text += &format!(" Needs {}.", needs.join(", "));
    }
    // The entry points are the generated scripts: one plain-`sh` script per step, runnable by
    // anyone with nothing but a shell.
    let example = if tool.step("test").is_some() {
        Some("test")
    } else {
        names.first().copied()
    };
    if let Some(example) = example {
        text += &format!(
            " Run `./.harness/tools/{example}`; the scripts are generated from the manifest and never edited by hand (`harness tool generate` writes them again)."
        );
    }
    let problems = tool.environment_problems();
    if problems.is_empty() {
        text += " This machine is ready; `harness doctor` says so before every run.";
    } else {
        text += &format!(" This machine is not ready: {}.", problems.join("; "));
    }
    Ok(text)
}

// --- detection writes the tool -------------------------------------------------------------------

impl Manifest {
    /// The file a person reads and reviews: the header says what it is, then the toolchains, then the
    /// steps in the order they run.
    pub fn to_text(&self) -> Result<String> {
        let mut out = String::from(
            "# How this repository builds, tests and deploys. Written by harness from what the files say, then reviewed and versioned with the code.\n# `harness doctor` checks a machine against it before anything runs; what is learned the hard \
             way goes in as a step, never into a note.\n\nversion = 1\n",
        );
        for toolchain in &self.toolchains {
            out.push_str("\n[[toolchain]]\n");
            for (key, value) in [
                ("name", Some(Value::String(toolchain.name.clone()))),
                (
                    "need",
                    (!toolchain.need.is_empty()).then(|| Value::String(toolchain.need.clone())),
                ),
                (
                    "check",
                    (!toolchain.check.is_empty()).then(|| Value::String(toolchain.check.clone())),
                ),
            ] {
                if let Some(value) = value {
                    out.push_str(&format!(
                        "{} = {}\n",
                        key,
                        crate::toml_edit::format_value(&value)?
                    ));
                }
            }
            for (key, value) in &toolchain.rest {
                out.push_str(&format!(
                    "{} = {}\n",
                    crate::toml_edit::format_key(key),
                    crate::toml_edit::format_value(value)?
                ));
            }
        }
        for step in self.ordered()? {
            out.push_str("\n[[step]]\n");
            let mut fields: Vec<(&str, Option<Value>)> = vec![
                ("name", Some(Value::String(step.name.clone()))),
                ("run", Some(Value::String(step.run.clone()))),
                ("timeout", step.timeout.clone().map(Value::String)),
                ("check", step.check.clone().map(Value::String)),
            ];
            if !step.after.is_empty() {
                fields.push((
                    "after",
                    Some(Value::Array(
                        step.after
                            .iter()
                            .map(|other| Value::String(other.clone()))
                            .collect(),
                    )),
                ));
            }
            fields.push(("why", step.why.clone().map(Value::String)));
            fields.push((
                "learned_from",
                (!step.learned_from.is_empty()).then(|| {
                    Value::Array(
                        step.learned_from
                            .iter()
                            .map(|id| Value::String(id.clone()))
                            .collect(),
                    )
                }),
            ));
            for (key, value) in fields {
                if let Some(value) = value {
                    out.push_str(&format!(
                        "{} = {}\n",
                        key,
                        crate::toml_edit::format_value(&value)?
                    ));
                }
            }
            for (key, value) in &step.rest {
                out.push_str(&format!(
                    "{} = {}\n",
                    crate::toml_edit::format_key(key),
                    crate::toml_edit::format_value(value)?
                ));
            }
        }
        for (key, value) in &self.rest {
            out.push_str(&format!(
                "{} = {}\n",
                crate::toml_edit::format_key(key),
                crate::toml_edit::format_value(value)?
            ));
        }
        Ok(out)
    }
}

/// What the files at `root` say the repository needs: a manifest file names its toolchain and its
/// version; a lockfile or a build file names a runtime.
fn toolchains_in(root: &Path) -> Vec<Toolchain> {
    let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap_or_default();
    let first = |text: &str, pattern: &str| -> Option<String> {
        regex::Regex::new(pattern)
            .ok()?
            .captures(text)
            .map(|found| found[1].to_string())
    };
    let mut out = Vec::new();
    let chain = |name: &str, need: String, check: &str| Toolchain {
        name: name.to_string(),
        need,
        check: check.to_string(),
        rest: Map::new(),
    };
    let go = read("go.mod");
    if !go.is_empty() {
        let need = first(&go, r"(?m)^go\s+(\d+\.\d+)")
            .map(|version| format!(">={version}"))
            .unwrap_or_default();
        out.push(chain("go", need, "go version"));
    }
    let cargo = read("Cargo.toml");
    if !cargo.is_empty() {
        let need = first(&cargo, r#"(?m)^rust-version\s*=\s*"(\d+\.\d+)"#)
            .map(|version| format!(">={version}"))
            .unwrap_or_default();
        out.push(chain("rustc", need, "rustc --version"));
    }
    let package = read("package.json");
    if !package.is_empty() {
        let need = first(&package, r#""node"\s*:\s*"(?:>=|\^|~|=|v)?(\d+)"#).unwrap_or_default();
        out.push(chain("node", need, "node --version"));
    }
    for build in ["pom.xml", "build.gradle", "build.gradle.kts"] {
        if root.join(build).is_file() {
            out.push(chain("java", String::new(), "java -version 2>&1"));
            break;
        }
    }
    for build in ["pyproject.toml", "requirements.txt", "setup.py"] {
        if root.join(build).is_file() {
            out.push(chain("python3", String::new(), "python3 --version"));
            break;
        }
    }
    if out.is_empty() {
        return out;
    }
    // Every command a step names is run through a shell; the shell is the first thing needed.
    out.insert(0, chain("sh", String::new(), "sh --version"));
    out
}

/// The tool detection writes for the repository at `root`: the one command that says the tree is
/// good, as the `test` step, and the toolchains the files name.
pub fn propose(root: &Path) -> Result<Manifest> {
    let (gate, _) = crate::bootstrap::detect_gate(root);
    let mut tool = Manifest {
        version: 1,
        toolchains: toolchains_in(root),
        steps: Vec::new(),
        rest: Map::new(),
    };
    if !gate.is_empty() {
        tool.steps.push(Step {
            name: "test".to_string(),
            run: gate,
            ..Step::default()
        });
    }
    Ok(tool)
}

/// Write the detected tool into the repository, where there is none. A manifest that is already
/// there is somebody's work — steps learned the hard way live in it — and is never overwritten.
/// The set of scripts and skills comes with the manifest.
pub fn write(root: &Path) -> Result<Option<PathBuf>> {
    let path = root.join(MANIFEST);
    if path.is_file() {
        return Ok(None);
    }
    let text = propose(root)?.to_text()?;
    Manifest::parse(&text)?; // what is written is what is read
    util::atomic_write(&path, &text, util::DEFAULT_MODE)?;
    generate(root)?;
    Ok(Some(path))
}

// --- the generated set ---------------------------------------------------------------------------

/// The manifest of the repository at `root`, or an error that says how one comes to be: nothing
/// generates from nothing.
fn require_manifest(root: &Path) -> Result<Manifest> {
    Manifest::load(root)?.ok_or_else(|| {
        HarnessError::new(format!(
            "no {MANIFEST} at {}: `harness bootstrap --write` writes one from what the files say",
            root.display()
        ))
    })
}

/// Write the set the manifest generates under [`SCRIPTS`]: one plain-`sh` script per step (and
/// `check`, for the toolchains), a skill per step, and the README that says how the directory
/// changes. A file already as it should be is left alone. Returns the paths, relative to `root`.
pub fn generate(root: &Path) -> Result<Vec<PathBuf>> {
    let manifest = require_manifest(root)?;
    toolgen::generate(root, &manifest)
}

/// Every generated file that is missing, or that a hand has edited since it was generated.
pub fn drift(root: &Path) -> Result<Vec<String>> {
    let manifest = require_manifest(root)?;
    toolgen::drift(root, &manifest)
}

// --- a fix made by hand -------------------------------------------------------------------------

/// A command that failed and later passed on the same commit: the machine changed in between.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandFix {
    pub repo: PathBuf,
    pub command: String,
    pub head: String,
    /// The failing run.
    pub failed: String,
    /// The passing run that followed it.
    pub passed: String,
    /// When the failing run started.
    pub at: String,
}

/// Every hand fix of a task, oldest first.
pub fn hand_fixes(task: &Task) -> Vec<HandFix> {
    let mut found = Vec::new();
    for repo in repos(task) {
        let project = Project::new(&repo);
        // (command, commit) -> the runs, in the order they were made.
        let mut groups: BTreeMap<(String, String), Vec<Value>> = BTreeMap::new();
        for run in evidence::entries(&project, 0, &task.id) {
            let (Some(command), Some(head)) = (
                run.get("command").and_then(Value::as_str),
                run.get("head").and_then(Value::as_str),
            ) else {
                continue;
            };
            if command.is_empty() || head.is_empty() {
                continue;
            }
            groups
                .entry((command.to_string(), head.to_string()))
                .or_default()
                .push(run);
        }
        for ((command, head), runs) in groups {
            let mut failed: Option<&Value> = None;
            for run in &runs {
                let code = run.get("exit_code").and_then(Value::as_i64);
                match (failed, code) {
                    (None, Some(code)) if code != 0 => failed = Some(run),
                    (Some(earlier), Some(0)) => {
                        let id = |run: &Value| {
                            run.get("id")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string()
                        };
                        found.push(HandFix {
                            repo: repo.clone(),
                            command: util::one_line(&command, 120),
                            head: head.clone(),
                            failed: id(earlier),
                            passed: id(run),
                            at: earlier
                                .get("at")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string(),
                        });
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
    found.sort_by(|one, other| one.at.cmp(&other.at));
    found
}

/// The repositories a task's evidence can be filed under: its root, and every repository under it.
fn repos(task: &Task) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if task.root.is_empty() {
        return out;
    }
    let root = Path::new(&task.root);
    out.push(root.to_path_buf());
    for baseline in &task.baselines {
        if !baseline.path.is_empty() {
            out.push(root.join(&baseline.path));
        }
    }
    out
}

/// The newest moment anything under `path` was written.
fn newest(path: &Path, visits: &mut usize) -> Option<SystemTime> {
    *visits -= 1;
    if *visits == 0 {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    let mut latest = meta.modified().ok();
    if meta.is_dir() {
        for entry in std::fs::read_dir(path).ok()?.flatten() {
            if let Some(found) = newest(&entry.path(), visits) {
                latest = latest.max(Some(found));
            }
        }
    }
    latest
}

/// When `path` was last written, when it is there at all.
fn written_at(path: &Option<PathBuf>) -> Option<SystemTime> {
    std::fs::metadata(path.as_ref()?).ok()?.modified().ok()
}

/// Whether the tool of the repository at `root` was written after `moment`.
fn tool_changed_since(root: &Path, moment: SystemTime) -> bool {
    let mut visits = 20_000usize;
    newest(&root.join(MANIFEST), &mut visits).is_some_and(|written| written > moment)
        || newest(&root.join(SCRIPTS), &mut visits).is_some_and(|written| written > moment)
}

/// The notes that say a hand fix was a change of code: `task.tool_notes`.
fn notes(task: &Task) -> &[Value] {
    task.rest
        .get("tool_notes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// Say that a hand fix was the code after all, and what changed. Kept on the task like an
/// attestation: visible, with its reason.
pub fn note(task: &mut Task, failed: &str, passed: &str, because: &str) -> Result<()> {
    let because = util::one_line(because, 300);
    if because.chars().count() < 8 {
        bail!(
            "say what changed between the two runs: `harness tool note {failed} {passed} --because \"<the change, in a sentence>\"`"
        );
    }
    let pair = hand_fixes(task)
        .into_iter()
        .find(|fix| fix.failed == failed && fix.passed == passed)
        .ok_or_else(|| {
            HarnessError::new(format!(
                "no run {failed} failed and then passed as {passed} on the same commit in this task (`harness evidence list`)"
            ))
        })?;
    let entry = util::object(vec![
        ("failed", Value::String(pair.failed.clone())),
        ("passed", Value::String(pair.passed.clone())),
        ("because", Value::String(because)),
        ("at", Value::String(util::iso(util::now()))),
    ]);
    let mut list = notes(task).to_vec();
    list.push(entry);
    task.rest
        .insert("tool_notes".to_string(), Value::Array(list));
    tasks::save(task)
}

/// Whether some manifest of the task's repositories learned this pair: a step whose `learned_from`
/// names both runs is the answer, in the tool itself.
fn learned(task: &Task, fix: &HandFix) -> bool {
    repos(task).iter().any(|repo| match Manifest::load(repo) {
        Ok(Some(manifest)) => manifest.steps.iter().any(|step| {
            step.learned_from.iter().any(|id| id == &fix.failed)
                && step.learned_from.iter().any(|id| id == &fix.passed)
        }),
        _ => false,
    })
}

/// Learn a hand fix into the tool (M11): the pair `failed`/`passed` must be one of the task's hand
/// fixes, and the step that comes out of it runs `run`, skips when `check` passes, and carries
/// `what` as its `why` and the two runs as `learned_from`. The step that runs the hand fix's
/// command runs the fix first — `build` and `test` when none does. The manifest is written only
/// when what is written reads back, the set is generated again, and the journal keeps `tool.learn`
/// with both ids and the step's name.
pub fn learn(
    task: &mut Task,
    root: &Path,
    failed: &str,
    passed: &str,
    what: &str,
    run: &str,
    check: Option<&str>,
    name: Option<&str>,
) -> Result<Step> {
    let what = util::one_line(what, 300);
    if what.chars().count() < 8 {
        bail!(
            "say what was done to the machine between the two runs: `harness tool learn --failed \
             {failed} --passed {passed} --what \"<what was done>\" --run \"<the command that does \
             it>\"`"
        );
    }
    let run = run.trim();
    if run.is_empty() {
        bail!(
            "say the command that does what was done by hand: `harness tool learn --failed \
             {failed} --passed {passed} --what \"…\" --run \"<the command>\"`"
        );
    }
    let fix = hand_fixes(task)
        .into_iter()
        .find(|fix| fix.failed == failed && fix.passed == passed)
        .ok_or_else(|| {
            HarnessError::new(format!(
                "no run {failed} failed and then passed as {passed} on the same commit in this task (`harness evidence list`)"
            ))
        })?;
    let mut manifest = require_manifest(root)?;
    if let Some(again) = manifest.steps.iter().find(|step| {
        step.learned_from.iter().any(|id| id == failed)
            && step.learned_from.iter().any(|id| id == passed)
    }) {
        bail!(
            "the pair {failed}/{passed} is already learned into this tool as step {name}; \
             `harness tool generate` writes the set again",
            name = again.name
        );
    }
    let name = match name {
        Some(name) => {
            if manifest.step(name).is_some() {
                bail!("{MANIFEST} already has a step named {name}");
            }
            name.to_string()
        }
        None => {
            let mut number = 1;
            while manifest.step(&format!("learn-{number}")).is_some() {
                number += 1;
            }
            format!("learn-{number}")
        }
    };
    let step = Step {
        name: name.clone(),
        run: run.to_string(),
        timeout: None,
        after: Vec::new(),
        check: check.map(str::to_string),
        why: Some(what.clone()),
        learned_from: vec![failed.to_string(), passed.to_string()],
        rest: Map::new(),
    };
    let host = manifest
        .steps
        .iter()
        .position(|step| util::one_line(&step.run, 120) == fix.command);
    match host {
        Some(index) => {
            let host = &mut manifest.steps[index];
            if !host.after.contains(&name) {
                host.after.push(name.clone());
            }
        }
        None => {
            for known in ["build", "test"] {
                if let Some(host) = manifest.step_mut(known) {
                    if !host.after.contains(&name) {
                        host.after.push(name.clone());
                    }
                }
            }
        }
    }
    manifest.steps.push(step.clone());
    let text = manifest.to_text()?;
    Manifest::parse(&text)?; // what is written is what is read
    util::atomic_write(&root.join(MANIFEST), &text, util::DEFAULT_MODE)?;
    generate(root)?;
    journal::log(
        "tool.learn",
        Some(&Project::new(root)),
        vec![
            ("task", Value::String(task.id.clone())),
            ("failed", Value::String(failed.to_string())),
            ("passed", Value::String(passed.to_string())),
            ("step", Value::String(name.clone())),
            ("what", Value::String(what)),
        ],
    );
    Ok(step)
}

/// What the stop gate asks of a task's hand fixes: each is answered by a step learned into the
/// tool, by a change to the repository's tool since the failing run, or by a note that says it was
/// the code.
pub fn problems(task: &Task) -> Vec<String> {
    let mut out = Vec::new();
    for fix in hand_fixes(task) {
        let noted = notes(task).iter().any(|note| {
            note.get("failed").and_then(Value::as_str) == Some(fix.failed.as_str())
                && note.get("passed").and_then(Value::as_str) == Some(fix.passed.as_str())
        });
        if noted || learned(task, &fix) {
            continue;
        }
        // Both times are the file system's own: a run's directory was last written when the run
        // ended, and the tool's files carry the moment they were written. Clocks that can be pinned
        // for a test never enter into it.
        let Some(since) = written_at(&evidence::locate(&Project::new(&fix.repo), &fix.failed))
        else {
            continue; // the failing run's record is gone: nothing can be asked in its name
        };
        if tool_changed_since(&fix.repo, since) {
            continue;
        }
        out.push(format!(
            "`{command}` failed at {at} ({failed}) and passed later ({passed}) on the same commit {head}: what changed was the machine, not the code. A fix made by hand is learned again by the next session — put it in the tool: `harness tool learn --failed {failed} --passed {passed} --what \"<what was done to the machine>\" --run \"<the command that does it>\" [--check \"<true when already done>\"] [--name <step>]`, which writes the step into `{manifest}` and generates the scripts under `{scripts}/`. If it was the code after all, say what changed: `harness tool note {failed} {passed} --because \"<the change, in a sentence>\"`.",
            command = fix.command,
            at = fix.at,
            failed = fix.failed,
            passed = fix.passed,
            head = fix.head,
            manifest = MANIFEST,
            scripts = SCRIPTS,
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evidence::CommandSpec;
    use crate::paths;
    use crate::testutil::{self, Home};
    use crate::util::TempDir;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    struct World {
        repo: PathBuf,
        project: Project,
        task: Task,
        _home: Home,
    }

    fn world(prefix: &str) -> World {
        let home = Home::new(prefix);
        let repo = home.dir.path().join("repo");
        testutil::repository(&repo);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let project = Project::new(&repo);
        let task = tasks::create(
            &repo,
            None,
            "Ship the filter",
            "",
            "",
            None,
            true,
            &[],
            &[],
            &[],
            None,
        )
        .unwrap();
        World {
            repo,
            project,
            task,
            _home: home,
        }
    }

    fn prove(world: &World, command: &str) -> evidence::Evidence {
        evidence::run_recorded(
            &world.project,
            &CommandSpec::Shell(command.to_string()),
            "",
            &world.task.id,
            None,
            &[],
            false,
            None,
        )
        .unwrap()
    }

    const TOOL: &str = r#"
version = 1

[[toolchain]]
name = "go"
need = ">=1.27"

[[toolchain]]
name = "node"
need = "22"
check = "node --version"

[[step]]
name = "setup"
run = ".harness/tools/setup.sh"
check = "test -x build/bin/old-rpc"

[[step]]
name = "test"
run = "make test"
timeout = "20m"
after = ["build"]

[[step]]
name = "build"
run = "make build"
after = ["setup"]

[[step]]
name = "deploy"
run = "build/deploy/uat.sh"
timeout = "1h30m"
after = ["build"]
"#;

    #[test]
    fn a_tool_says_what_it_needs_and_in_what_order_it_runs() {
        let tool = Manifest::parse(TOOL).unwrap();
        let names: Vec<&str> = tool
            .ordered()
            .unwrap()
            .iter()
            .map(|step| step.name.as_str())
            .collect();
        assert_eq!(names, ["setup", "build", "test", "deploy"]);
        let gate: Vec<&str> = tool
            .gate()
            .unwrap()
            .iter()
            .map(|step| step.name.as_str())
            .collect();
        assert_eq!(
            gate,
            ["setup", "build", "test"],
            "the gate runs up to test, and what test waits for"
        );
        assert_eq!(
            tool.step("deploy").unwrap().timeout.as_deref(),
            Some("1h30m")
        );
        assert!(
            Manifest::parse("version = 1\n")
                .unwrap()
                .gate()
                .unwrap()
                .is_empty(),
            "no test step verifies nothing"
        );
    }

    #[test]
    fn a_tool_that_cannot_run_is_refused_when_it_is_read() {
        let unknown_version = "version = 2\n".to_string();
        assert!(Manifest::parse(&unknown_version)
            .unwrap_err()
            .message
            .contains("version 2"));
        let waits_for_itself = "version = 1\n[[step]]\nname = \"a\"\nrun = \"x\"\nafter = [\"b\"]\n[[step]]\nname = \"b\"\nrun = \"y\"\nafter = [\"a\"]\n";
        assert!(Manifest::parse(waits_for_itself)
            .unwrap_err()
            .message
            .contains("wait for one another"));
        let missing = "version = 1\n[[step]]\nname = \"a\"\nrun = \"x\"\nafter = [\"gone\"]\n";
        assert!(Manifest::parse(missing)
            .unwrap_err()
            .message
            .contains("which the tool does not have"));
        let slow = "version = 1\n[[step]]\nname = \"a\"\nrun = \"x\"\ntimeout = \"soon\"\n";
        assert!(Manifest::parse(slow)
            .unwrap_err()
            .message
            .contains("not a time limit"));
        let twice = "version = 1\n[[step]]\nname = \"a\"\nrun = \"x\"\n[[step]]\nname = \"a\"\nrun = \"y\"\n";
        assert!(Manifest::parse(twice)
            .unwrap_err()
            .message
            .contains("named twice"));
    }

    #[test]
    fn a_time_limit_is_read_the_way_a_person_writes_it() {
        assert_eq!(seconds("10m"), Some(600.0));
        assert_eq!(seconds("90s"), Some(90.0));
        assert_eq!(seconds("1h"), Some(3600.0));
        assert_eq!(seconds("1h30m"), Some(5400.0));
        assert_eq!(seconds("2.5"), Some(2.5));
        assert_eq!(seconds("soon"), None);
        assert_eq!(seconds(""), None);
        assert_eq!(seconds("0"), None);
    }

    #[test]
    fn a_version_is_judged_against_what_the_tool_needs() {
        assert_eq!(
            version_in("go version go1.27.3 darwin/arm64"),
            Some((1, 27, 3))
        );
        assert_eq!(version_in("v22.11.0"), Some((22, 11, 0)));
        assert_eq!(version_in("1.27"), Some((1, 27, 0)));
        assert_eq!(version_in("no numbers here"), None);
        assert!(satisfies((1, 27, 3), ">=1.27"));
        assert!(satisfies((1, 28, 0), ">=1.27"));
        assert!(!satisfies((1, 26, 9), ">=1.27"));
        assert!(satisfies((22, 11, 0), "22"));
        assert!(!satisfies((20, 11, 0), "22"));
        assert!(satisfies((1, 27, 3), "=1.27.3"));
        assert!(!satisfies((1, 27, 4), "=1.27.3"));
        assert!(
            satisfies((9, 9, 9), ""),
            "a toolchain with no constraint is satisfied by any"
        );
    }

    #[test]
    fn a_machine_without_what_the_tool_needs_is_told_what_to_fix() {
        let tool = Manifest::parse(TOOL).unwrap();
        // `node --version` does not run everywhere a test runs; the check must not assume it does.
        let tool = Manifest {
            toolchains: vec![
                Toolchain {
                    name: "sh".to_string(),
                    need: ">=1".to_string(),
                    check: "echo sh 1.2.3".to_string(),
                    ..Toolchain::default()
                },
                Toolchain {
                    name: "ghost".to_string(),
                    need: String::new(),
                    check: "harness-no-such-command-xyz --version".to_string(),
                    ..Toolchain::default()
                },
                Toolchain {
                    name: "old".to_string(),
                    need: ">=2".to_string(),
                    check: "echo old 1.0".to_string(),
                    ..Toolchain::default()
                },
            ],
            ..tool
        };
        let problems = tool.environment_problems();
        assert_eq!(problems.len(), 2, "{problems:#?}");
        assert!(
            problems[0].contains("ghost") && problems[0].contains("did not run"),
            "{}",
            problems[0]
        );
        assert!(
            problems[1].contains("this machine has 1.0.0, the tool needs >=2"),
            "{}",
            problems[1]
        );
        assert_eq!(
            Manifest::default().environment_problems(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn what_the_files_say_is_written_as_a_tool_that_reads_back_the_same() {
        let scratch = TempDir::new("tools-propose-").expect("a scratch directory");
        let root = scratch.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("go.mod"),
            "module demo\n\ngo 1.27\n\nrequire x v1.0.0\n",
        )
        .unwrap();
        std::fs::write(root.join("Makefile"), "verify:\n\tgo test ./...\n").unwrap();
        let tool = propose(&root).unwrap();
        assert_eq!(
            tool.toolchains
                .iter()
                .map(|toolchain| (toolchain.name.as_str(), toolchain.need.as_str()))
                .collect::<Vec<_>>(),
            [("sh", ""), ("go", ">=1.27")]
        );
        assert_eq!(
            tool.step("test").map(|step| step.run.as_str()),
            Some("make verify")
        );
        let text = tool.to_text().unwrap();
        assert!(
            text.contains(
                "[[toolchain]]\nname = \"go\"\nneed = \">=1.27\"\ncheck = \"go version\"\n"
            ),
            "{text}"
        );
        assert_eq!(
            Manifest::parse(&text).unwrap(),
            tool,
            "written as it is read"
        );

        // Written once; what is there is somebody's work.
        assert_eq!(write(&root).unwrap(), Some(root.join(MANIFEST)));
        let learned = std::fs::read_to_string(root.join(MANIFEST)).unwrap()
            + "\n[[step]]\nname = \"setup\"\nrun = \".harness/tools/setup.sh\"\n";
        std::fs::write(root.join(MANIFEST), &learned).unwrap();
        assert_eq!(write(&root).unwrap(), None, "never overwritten");
        assert_eq!(
            std::fs::read_to_string(root.join(MANIFEST)).unwrap(),
            learned
        );

        // A Makefile with a known target wins over package.json; gone, the script is the gate.
        std::fs::remove_file(root.join("Makefile")).unwrap();
        std::fs::write(
            root.join("package.json"),
            "{\"scripts\": {\"test\": \"vitest run\"}, \"engines\": {\"node\": \">=22\"}}\n",
        )
        .unwrap();
        let node = propose(&root).unwrap();
        assert!(
            node.toolchains
                .iter()
                .any(|toolchain| toolchain.name == "node" && toolchain.need == "22"),
            "{node:#?}"
        );
        assert_eq!(
            node.step("test").map(|step| step.run.as_str()),
            Some("npm run test")
        );
    }

    #[test]
    fn a_repository_that_names_nothing_gets_a_tool_with_nothing_in_it() {
        let scratch = TempDir::new("tools-empty-").expect("a scratch directory");
        let root = scratch.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let tool = propose(&root).unwrap();
        assert!(tool.toolchains.is_empty() && tool.steps.is_empty());
        assert_eq!(write(&root).unwrap(), Some(root.join(MANIFEST)));
        assert_eq!(Manifest::load(&root).unwrap(), Some(tool));
        assert!(
            Manifest::load(&scratch.path()).unwrap().is_none(),
            "no file, no tool"
        );
    }

    #[test]
    fn a_command_that_failed_and_passed_on_the_same_commit_is_a_fix_made_by_hand() {
        let world = world("tools-hand-");
        assert!(hand_fixes(&world.task).is_empty());
        let failed = prove(&world, "test -f ready");
        assert_eq!(failed.exit_code, 1);
        assert!(
            hand_fixes(&world.task).is_empty(),
            "a failure alone fixes nothing"
        );
        std::fs::write(world.repo.join("ready"), "").unwrap();
        let passed = prove(&world, "test -f ready");
        assert_eq!(passed.exit_code, 0);

        let fixes = hand_fixes(&world.task);
        assert_eq!(fixes.len(), 1, "{fixes:#?}");
        assert_eq!(
            (fixes[0].failed.as_str(), fixes[0].passed.as_str()),
            (failed.id.as_str(), passed.id.as_str())
        );
        assert_eq!(fixes[0].command, "test -f ready");

        let asked = problems(&world.task);
        assert_eq!(asked.len(), 1, "{asked:#?}");
        assert!(
            asked[0].contains(&failed.id) && asked[0].contains(&passed.id),
            "{}",
            asked[0]
        );
        assert!(asked[0].contains(MANIFEST), "{}", asked[0]);

        // The fix written into the tool: the question is answered.
        std::fs::create_dir_all(world.repo.join(SCRIPTS)).unwrap();
        std::fs::write(
            world.repo.join(SCRIPTS).join("setup.sh"),
            "#!/bin/sh\ntouch ready\n",
        )
        .unwrap();
        assert!(problems(&world.task).is_empty());

        // A failure answered by a commit is the code's own business: the two runs are on different
        // commits, and nobody asks.
        let failed_again = prove(&world, "test -f later");
        std::fs::write(world.repo.join("later"), "").unwrap();
        testutil::git(&world.repo, &["git", "add", "-A"]);
        testutil::git(
            &world.repo,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "-m",
                "later",
            ],
        );
        std::fs::write(world.repo.join("later"), "again\n").unwrap();
        let passed_again = prove(&world, "test -f later");
        assert_ne!(failed_again.head, passed_again.head);
        assert_eq!(
            hand_fixes(&world.task).len(),
            1,
            "only the pair on one commit"
        );
        assert!(problems(&world.task).is_empty());
    }

    #[test]
    fn a_note_says_it_was_the_code_and_is_kept_on_the_task() {
        let world = world("tools-note-");
        let failed = prove(&world, "test -f ready");
        std::fs::write(world.repo.join("ready"), "").unwrap();
        let passed = prove(&world, "test -f ready");
        let mut task = tasks::load(&world.task.id).unwrap();
        assert!(note(&mut task, &failed.id, &passed.id, "code")
            .unwrap_err()
            .message
            .contains("say what changed"));
        assert!(note(
            &mut task,
            &passed.id,
            &failed.id,
            "the order is the other way round"
        )
        .is_err());
        note(
            &mut task,
            &failed.id,
            &passed.id,
            "the fixture file was missing from the commit; added",
        )
        .unwrap();
        assert!(problems(&task).is_empty());
        let kept = tasks::load(&world.task.id).unwrap();
        assert_eq!(notes(&kept).len(), 1);
        assert_eq!(
            notes(&kept)[0].get("because").and_then(Value::as_str),
            Some("the fixture file was missing from the commit; added")
        );
    }

    // --- the generated set -----------------------------------------------------------------------

    /// A manifest with a toolchain, the usual steps and one learned step, written as the
    /// repository's tool.
    const GENERATED: &str = r#"
version = 1

[[toolchain]]
name = "go"
need = ">=1.27"
check = "echo go version go1.27.3 darwin/arm64"

[[step]]
name = "setup"
run = "echo setup > setup.stamp"

[[step]]
name = "build"
run = "echo built > build.stamp"
after = ["setup"]

[[step]]
name = "learn-1"
run = "touch ready"
check = "test -f ready"
why = "the fixture file was missing from the machine"
learned_from = ["E-20261218-aaaaaa", "E-20261218-bbbbbb"]
after = ["build"]

[[step]]
name = "test"
run = "make test"
timeout = "20m"
after = ["build", "learn-1"]
"#;

    /// Write `text` as the manifest of the repository at `root`.
    fn write_tool(root: &Path, text: &str) {
        std::fs::create_dir_all(root.join(".harness")).unwrap();
        std::fs::write(root.join(MANIFEST), text).unwrap();
    }

    /// Run a generated script from a directory that is not the repository's.
    ///
    /// Seen once on a Linux runner: the second script, a second after it was generated and
    /// after the first had run, was "text file busy" at exec — though nothing of ours writes it
    /// then. A file in a directory only this test knows does not stay busy, so the spawn is tried
    /// again; what the test is about is what the script does once it runs.
    fn execute(script: &Path, cwd: &Path) -> std::process::Output {
        let mut attempts = 0;
        loop {
            match std::process::Command::new(script).current_dir(cwd).output() {
                Ok(outcome) => return outcome,
                Err(error) if attempts < 20 && error.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    attempts += 1;
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Err(error) => panic!("{}: {error}", script.display()),
            }
        }
    }

    #[test]
    fn generate_writes_the_scripts_skills_and_readme_and_leaves_a_right_set_alone() {
        let scratch = TempDir::new("tools-generate-").expect("a scratch directory");
        let root = scratch.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        write_tool(&root, GENERATED);
        let written = generate(&root).unwrap();
        let shown: Vec<String> = written
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        assert_eq!(
            shown,
            [
                ".harness/tools/check",
                ".harness/tools/setup",
                ".harness/tools/build",
                ".harness/tools/learn-1",
                ".harness/tools/test",
                ".harness/tools/skills/setup.md",
                ".harness/tools/skills/build.md",
                ".harness/tools/skills/learn-1.md",
                ".harness/tools/skills/test.md",
                ".harness/tools/README.md",
            ],
            "the checks first, then the steps in the order they run, a skill per step, the README"
        );
        for name in ["check", "setup", "build", "learn-1", "test"] {
            let mode = std::fs::metadata(root.join(".harness/tools").join(name))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o755, "{name} is executable");
        }
        let script = std::fs::read_to_string(root.join(".harness/tools/test")).unwrap();
        assert!(
            script.starts_with("#!/bin/sh\n# Generated by harness from .harness/tools.toml"),
            "{script}"
        );
        assert!(script.contains("set -eu\n"), "{script}");
        assert!(
            script.contains(
                "echo go version go1.27.3 darwin/arm64 | tool_ok '>=1.27' || { echo \"this tool \
                 needs go >=1.27; run ./.harness/tools/setup\"; exit 1; }"
            ),
            "the toolchain checks are fail-fast lines at the top: {script}"
        );
        assert!(
            !script.contains("--force"),
            "a step without a check has no skip: {script}"
        );
        // The learned step has a check: its script skips itself, before the toolchain lines and
        // the steps it depends on.
        let fix_script = std::fs::read_to_string(root.join(".harness/tools/learn-1")).unwrap();
        let forced = fix_script.find("--force").unwrap();
        let skip = fix_script
            .find("elif sh -c 'test -f ready' >/dev/null 2>&1; then")
            .unwrap();
        let toolchain = fix_script.find("| tool_ok").unwrap();
        let dependency = fix_script.find("\"$dir/build\"").unwrap();
        assert!(
            forced < skip && skip < toolchain && toolchain < dependency,
            "skip, then checks, then what it depends on, then its command: {fix_script}"
        );
        let lines: Vec<&str> = script.lines().collect();
        let build = lines
            .iter()
            .position(|line| *line == "\"$dir/build\"")
            .unwrap();
        let fix = lines
            .iter()
            .position(|line| *line == "\"$dir/learn-1\"")
            .unwrap();
        let command = lines.iter().position(|line| *line == "make test").unwrap();
        assert!(
            build < fix && fix < command,
            "what it depends on first, its own command last: {script}"
        );
        assert!(
            script.trim_end().ends_with("make test"),
            "nothing dead after the command: {script}"
        );
        let skill = std::fs::read_to_string(root.join(".harness/tools/skills/learn-1.md")).unwrap();
        assert!(
            skill.contains("the fixture file was missing from the machine")
                && skill.contains("E-20261218-aaaaaa")
                && skill.contains("E-20261218-bbbbbb"),
            "the learned step's skill carries its reason and both runs: {skill}"
        );
        let readme = std::fs::read_to_string(root.join(".harness/tools/README.md")).unwrap();
        assert!(readme.contains("Never edit a generated file"), "{readme}");
        assert!(readme.contains("harness tool learn"), "{readme}");

        // The manifest reads back as it is written, learned steps included.
        let tool = Manifest::load(&root).unwrap().unwrap();
        assert_eq!(
            tool.step("learn-1").unwrap().learned_from,
            ["E-20261218-aaaaaa", "E-20261218-bbbbbb"]
        );
        assert_eq!(Manifest::parse(&tool.to_text().unwrap()).unwrap(), tool);

        // A set that is already right is not written again.
        let before: Vec<u64> = written
            .iter()
            .map(|path| std::fs::metadata(root.join(path)).unwrap().ino())
            .collect();
        assert_eq!(generate(&root).unwrap(), written);
        let after: Vec<u64> = written
            .iter()
            .map(|path| std::fs::metadata(root.join(path)).unwrap().ino())
            .collect();
        assert_eq!(before, after, "generating twice changes nothing");
        assert!(drift(&root).unwrap().is_empty());
    }

    #[test]
    fn a_generated_script_runs_from_anywhere_and_brings_what_it_depends_on() {
        let scratch = TempDir::new("tools-execute-").expect("a scratch directory");
        let root = scratch.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        write_tool(
            &root,
            r#"
version = 1

[[toolchain]]
name = "go"
need = ">=1.27"
check = "echo go version go1.27.3 darwin/arm64"

[[step]]
name = "setup"
run = "echo setup > setup.stamp"

[[step]]
name = "build"
run = "echo built > build.stamp"
after = ["setup"]

[[step]]
name = "test"
run = "echo ok"
after = ["build"]
"#,
        );
        generate(&root).unwrap();
        let elsewhere = TempDir::new("tools-execute-cwd-").expect("a scratch directory");
        let outcome = execute(&root.join(".harness/tools/test"), elsewhere.path());
        assert!(
            outcome.status.success(),
            "{}",
            String::from_utf8_lossy(&outcome.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&outcome.stdout).trim(), "ok");
        assert!(root.join("setup.stamp").exists(), "setup ran first");
        assert!(root.join("build.stamp").exists(), "build ran before test");
        // The check script is the toolchain checks alone.
        let check = execute(&root.join(".harness/tools/check"), elsewhere.path());
        assert!(
            check.status.success(),
            "{}",
            String::from_utf8_lossy(&check.stderr)
        );
        assert!(
            drift(&root).unwrap().is_empty(),
            "running the scripts is not drift"
        );
    }

    #[test]
    fn a_toolchain_the_script_cannot_see_stops_it_at_the_top_naming_what_to_run() {
        let scratch = TempDir::new("tools-check-").expect("a scratch directory");
        let root = scratch.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        write_tool(
            &root,
            r#"
version = 1

[[toolchain]]
name = "ghost"
need = ">=1"
check = "harness-no-such-command-xyz --version"

[[step]]
name = "setup"
run = "echo setup > setup.stamp"

[[step]]
name = "build"
run = "echo built > build.stamp"
"#,
        );
        generate(&root).unwrap();
        let elsewhere = TempDir::new("tools-check-cwd-").expect("a scratch directory");
        let outcome = execute(&root.join(".harness/tools/build"), elsewhere.path());
        assert!(!outcome.status.success());
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&outcome.stdout),
            String::from_utf8_lossy(&outcome.stderr)
        );
        assert!(
            said.contains("this tool needs ghost >=1; run ./.harness/tools/setup"),
            "{said}"
        );
        assert!(
            !root.join("build.stamp").exists(),
            "nothing ran past the checks"
        );
        // No setup step: the message names the manifest instead.
        write_tool(
            &root,
            r#"
version = 1

[[toolchain]]
name = "ghost"
need = ">=1"
check = "harness-no-such-command-xyz --version"

[[step]]
name = "build"
run = "echo built > build.stamp"
"#,
        );
        generate(&root).unwrap();
        let outcome = execute(&root.join(".harness/tools/check"), elsewhere.path());
        assert!(!outcome.status.success());
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&outcome.stdout),
            String::from_utf8_lossy(&outcome.stderr)
        );
        assert!(
            said.contains("install it; .harness/tools.toml says what this tool needs"),
            "{said}"
        );
    }

    #[test]
    fn drift_names_what_a_hand_changed_and_what_is_missing() {
        let scratch = TempDir::new("tools-drift-").expect("a scratch directory");
        let root = scratch.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        write_tool(&root, GENERATED);
        generate(&root).unwrap();
        assert!(drift(&root).unwrap().is_empty());
        std::fs::write(root.join(".harness/tools/test"), "#!/bin/sh\nmake test\n").unwrap();
        assert_eq!(
            drift(&root).unwrap(),
            ["edited by hand: .harness/tools/test"]
        );
        std::fs::remove_file(root.join(".harness/tools/README.md")).unwrap();
        let found = drift(&root).unwrap();
        assert!(
            found.contains(&"edited by hand: .harness/tools/test".to_string()),
            "{found:#?}"
        );
        assert!(
            found.contains(&"missing: .harness/tools/README.md".to_string()),
            "{found:#?}"
        );
        // Nothing generates from nothing: an error that says how one comes to be.
        let bare = scratch.path().join("bare");
        std::fs::create_dir_all(&bare).unwrap();
        assert!(drift(&bare).is_err());
        assert!(generate(&bare).is_err());
    }

    #[test]
    fn learn_turns_a_hand_fix_into_a_step_and_the_question_stays_answered() {
        let world = world("tools-learn-");
        write_tool(
            &world.repo,
            "version = 1\n\n[[step]]\nname = \"test\"\nrun = \"test -f ready\"\n",
        );
        let failed = prove(&world, "test -f ready");
        std::fs::write(world.repo.join("ready"), "").unwrap();
        let passed = prove(&world, "test -f ready");
        let mut task = tasks::load(&world.task.id).unwrap();

        // A reason of a few words says nothing.
        assert!(learn(
            &mut task,
            &world.repo,
            failed.id.as_str(),
            passed.id.as_str(),
            "x",
            "touch ready",
            None,
            None
        )
        .is_err());
        let step = learn(
            &mut task,
            &world.repo,
            failed.id.as_str(),
            passed.id.as_str(),
            "the fixture file was missing from the machine",
            "touch ready",
            Some("test -f ready"),
            None,
        )
        .unwrap();
        assert_eq!(step.name, "learn-1");
        assert_eq!(step.run, "touch ready");
        assert_eq!(step.check.as_deref(), Some("test -f ready"));
        assert_eq!(
            step.why.as_deref(),
            Some("the fixture file was missing from the machine")
        );
        assert_eq!(step.learned_from, [failed.id.clone(), passed.id.clone()]);

        // The manifest on disk carries the step, and the step it serves runs it first.
        let tool = Manifest::load(&world.repo).unwrap().unwrap();
        assert_eq!(tool.step("test").unwrap().after, ["learn-1"]);
        assert!(
            world.repo.join(".harness/tools/learn-1").is_file(),
            "the set was generated again"
        );
        assert!(drift(&world.repo).unwrap().is_empty());
        let script = std::fs::read_to_string(world.repo.join(".harness/tools/test")).unwrap();
        let fix = script
            .find("\"$dir/learn-1\"")
            .expect("the script calls the fix");
        let command = script
            .find("test -f ready")
            .expect("the script runs the step");
        assert!(
            fix < command,
            "the fix runs before the step that needed it: {script}"
        );

        // The stop gate's question is answered, with no file touched by hand.
        assert!(problems(&task).is_empty(), "{:?}", problems(&task));
        let kept = journal::tail(50, &["tool.learn"], "");
        assert_eq!(kept.len(), 1, "{kept:#?}");
        assert_eq!(kept[0]["failed"], Value::String(failed.id.clone()));
        assert_eq!(kept[0]["passed"], Value::String(passed.id.clone()));
        assert_eq!(kept[0]["step"], Value::String("learn-1".to_string()));

        // The same pair is not learned twice; a second pair gets the next number; a taken name and
        // a pair that is no hand fix are refused.
        assert!(learn(
            &mut task,
            &world.repo,
            failed.id.as_str(),
            passed.id.as_str(),
            "the fixture file was missing again",
            "touch ready",
            None,
            None
        )
        .is_err());
        assert!(learn(
            &mut task,
            &world.repo,
            failed.id.as_str(),
            passed.id.as_str(),
            "the fixture file was missing again",
            "touch ready",
            None,
            Some("test")
        )
        .is_err());
        let failed_again = prove(&world, "test -f other");
        std::fs::write(world.repo.join("other"), "").unwrap();
        let passed_again = prove(&world, "test -f other");
        let step = learn(
            &mut task,
            &world.repo,
            failed_again.id.as_str(),
            passed_again.id.as_str(),
            "the other fixture was missing from the machine",
            "touch other",
            None,
            None,
        )
        .unwrap();
        assert_eq!(step.name, "learn-2");
        assert_eq!(
            Manifest::load(&world.repo)
                .unwrap()
                .unwrap()
                .step("test")
                .unwrap()
                .after,
            ["learn-1", "learn-2"]
        );
        assert!(learn(
            &mut task,
            &world.repo,
            "E-00000000-ffffff",
            "E-00000000-ffff00",
            "no such pair of runs anywhere in this task",
            "true",
            None,
            None
        )
        .is_err());
    }

    #[test]
    fn the_brief_line_names_the_scripts_a_person_runs() {
        let scratch = TempDir::new("tools-line-").expect("a scratch directory");
        let root = scratch.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let none = line(&root).unwrap();
        assert!(
            none.contains("this repository has none yet"),
            "no manifest, no tool: {none}"
        );
        write_tool(
            &root,
            "version = 1\n\n[[toolchain]]\nname = \"go\"\nneed = \">=1.27\"\n\n[[step]]\nname = \"test\"\nrun = \"make test\"\nafter = [\"build\"]\n\n[[step]]\nname = \"build\"\nrun = \"make build\"\n",
        );
        let text = line(&root).unwrap();
        assert!(text.contains("`./.harness/tools/test`"), "{text}");
        assert!(text.contains("never edited by hand"), "{text}");
        assert!(text.contains("Needs go >=1.27."), "{text}");
        assert_eq!(text.lines().count(), 1, "one line for the brief: {text}");
    }
}
