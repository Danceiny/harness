//! The operations of the organization, the engineer and the project, as one list (H1).
//!
//! Three files declare them: the organization's (`[org] tools` in engineer.toml names it), the engineer's own and the
//! repository's. What an entry runs comes from the nearest file that says it. What it must ask about adds up: an agent
//! writes the repository's file, so a nearer file adds a requirement and never lifts one.
//!
//! A requirement holds through tripwires generated from the entry, so it also holds for its command typed directly.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::config::{self, Approval, ProjectConfig, Tool};
use crate::paths::{self, Project};
use crate::{contract, shell, util};

pub const KINDS: [&str; 4] = ["logs", "monitoring", "release", "rollback"];
pub const PROJECT: &str = "project";
pub const ENGINEER: &str = "engineer";
pub const ORGANIZATION: &str = "organization";
/// The organization's operations as its pack carries them, at the revision the project pins.
pub const PACK: &str = "organization pack";
/// What an operation is called at the gate when it is run by name; no agent tool is named like this.
const BY_NAME: &str = "x:";
/// The organization's file as last read, for when it cannot be.
const REMEMBERED: &str = "org-tools.json";

/// An operation as it runs here.
#[derive(Debug, Clone, Default)]
pub struct Entry {
    pub name: String,
    pub tool: Tool,
    pub source: &'static str,
    /// The farther files that declare the same name with another command.
    pub hides: Vec<&'static str>,
    /// Every approval a file declares for it; the project's as its contract has them.
    pub needs: Vec<Approval>,
    pub warnings: Vec<String>,
}

impl Entry {
    pub fn scenarios(&self) -> Vec<&str> {
        let mut found: Vec<&str> = Vec::new();
        for need in &self.needs {
            if !found.contains(&need.scenario.as_str()) {
                found.push(&need.scenario);
            }
        }
        found
    }
}

struct Scope {
    source: &'static str,
    tools: BTreeMap<String, Tool>,
}

/// The operation's name at the gate.
pub fn called(name: &str) -> String {
    format!("{BY_NAME}{name}")
}

/// Whether the gate is looking at an operation called by its name.
pub fn is_call(tool: &str) -> bool {
    tool.starts_with(BY_NAME)
}

/// Where the organization's catalogue is, when engineer.toml names one.
pub fn organization_file() -> Option<PathBuf> {
    organization_file_of(&engineer_table()?)
}

/// Where the organization's testbed providers are (H8): `[org] providers` in engineer.toml, a directory;
/// else `providers/` beside the organization's operations, when `[org] tools` names a directory.
pub fn organization_providers() -> Option<PathBuf> {
    let engineer = engineer_table()?;
    let org = engineer.get("org")?;
    if let Some(named) = org
        .get("providers")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|named| !named.is_empty())
    {
        return Some(paths::home().join(paths::expand_user(named)));
    }
    let named = org.get("tools")?.as_str()?.trim();
    let path = paths::home().join(paths::expand_user(named));
    (!named.is_empty() && path.is_dir()).then(|| path.join("providers"))
}

fn organization_file_of(engineer: &Map<String, Value>) -> Option<PathBuf> {
    let named = engineer.get("org")?.get("tools")?.as_str()?.trim();
    if named.is_empty() {
        return None;
    }
    let path = paths::home().join(paths::expand_user(named)); // `join` keeps an absolute path as it is
    Some(if path.is_dir() {
        path.join("tools.toml")
    } else {
        path
    })
}

fn engineer_table() -> Option<Map<String, Value>> {
    let path = paths::engineer_config();
    let text = std::fs::read_to_string(&path).ok()?;
    config::parse_toml(&path, &text).ok()
}

fn read_tools(
    raw: &Map<String, Value>,
    file: &str,
    problems: &mut Vec<String>,
) -> BTreeMap<String, Tool> {
    let mut found = BTreeMap::new();
    for (name, spec) in raw
        .get("tools")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        match serde_json::from_value::<Tool>(spec.clone()) {
            Ok(tool) => {
                found.insert(name.clone(), tool);
            }
            Err(error) => problems.push(format!("{file}: [tools.{name}]: {error}")),
        }
    }
    found
}

/// An operations file on its own: every entry, or what is wrong with it. A missing file has none.
pub fn read_file(path: &Path) -> Result<BTreeMap<String, Tool>, Vec<String>> {
    let shown = path.display().to_string();
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(vec![format!("{shown}: {error}")]),
    };
    let raw = config::parse_toml(path, &text).map_err(|error| vec![error.message])?;
    let mut problems: Vec<String> = raw
        .keys()
        .filter(|key| *key != "tools")
        .map(|key| {
            format!("{shown}: `{key}` is not an operation: only [tools.<name>] belongs here")
        })
        .collect();
    let tools = read_tools(&raw, &shown, &mut problems);
    if problems.is_empty() {
        Ok(tools)
    } else {
        Err(problems)
    }
}

/// The operations of the organization's pack at the pinned revision; none while it is not known here.
pub fn pack_tools(project: &Project) -> BTreeMap<String, Tool> {
    match crate::org_packs::pinned_tools(project) {
        crate::org_packs::PinnedTools::Synced(Some(path)) => read_file(&path).unwrap_or_default(),
        _ => BTreeMap::new(),
    }
}

/// The organization's catalogue; the copy last read when the file cannot be, so that what needed approval still does.
fn organization(path: &Path, problems: &mut Vec<String>) -> BTreeMap<String, Tool> {
    let copy = paths::home().join(REMEMBERED);
    let shown = path.display().to_string();
    let remembered = util::read_json(&copy).ok().flatten();
    let read = std::fs::read_to_string(path)
        .map_err(|error| format!("{shown}: {error}"))
        .and_then(|text| config::parse_toml(path, &text).map_err(|error| error.message));
    let raw = match read {
        Ok(raw) => {
            let now =
                json!({"path": shown, "tools": raw.get("tools").cloned().unwrap_or(json!({}))});
            if remembered.as_ref() != Some(&now) {
                if let Err(error) = util::write_json(&copy, &now, util::PRIVATE_MODE) {
                    problems.push(format!(
                        "the organization's operations could not be remembered: {error}"
                    ));
                }
            }
            now
        }
        Err(error) => {
            let copy = remembered.filter(|copy| copy["path"] == json!(shown));
            problems.push(format!(
                "the organization's operations cannot be read ({error}); {}",
                if copy.is_some() {
                    "the copy last read is in force"
                } else {
                    "none are known"
                }
            ));
            copy.unwrap_or_default()
        }
    };
    raw.as_object()
        .map(|raw| read_tools(raw, &shown, problems))
        .unwrap_or_default()
}

/// The files, nearest first: the project's, the engineer's, the organization's pack the project pins, the
/// organization's file the engineer names.
fn scopes(
    project: Option<&Project>,
    config: Option<&ProjectConfig>,
    problems: &mut Vec<String>,
) -> Vec<Scope> {
    let mut scopes = Vec::new();
    if let Some(config) = config {
        scopes.push(Scope {
            source: PROJECT,
            tools: config.tools.clone(),
        });
    }
    let engineer = engineer_table();
    if let Some(engineer) = &engineer {
        scopes.push(Scope {
            source: ENGINEER,
            tools: read_tools(engineer, "engineer.toml", problems),
        });
    }
    if let Some(project) = project {
        let tools = pack_tools(project);
        if !tools.is_empty() {
            scopes.push(Scope {
                source: PACK,
                tools,
            });
        }
    }
    if let Some(path) = engineer.as_ref().and_then(organization_file_of) {
        scopes.push(Scope {
            source: ORGANIZATION,
            tools: organization(&path, problems),
        });
    }
    scopes
}

/// What the project's contract holds in force for its operations and for its pack's, as one list.
fn accepted_needs(project: Option<&Project>) -> BTreeMap<String, Vec<Approval>> {
    let mut found = project
        .map(contract::operation_approvals)
        .unwrap_or_default();
    for (name, needs) in project.map(contract::pack_approvals).unwrap_or_default() {
        let kept = found.entry(name).or_default();
        for need in needs {
            if !kept.contains(&need) {
                kept.push(need);
            }
        }
    }
    found
}

/// Every operation that can be run here, by name, and what is wrong with the files.
pub fn entries(project: Option<&Project>) -> util::Result<(BTreeMap<String, Entry>, Vec<String>)> {
    let config = project.map(|project| project.config()).transpose()?;
    let mut problems = Vec::new();
    let scopes = scopes(project, config, &mut problems);
    let accepted = accepted_needs(project);
    Ok((merge(&scopes, &accepted), problems))
}

fn merge(scopes: &[Scope], accepted: &BTreeMap<String, Vec<Approval>>) -> BTreeMap<String, Entry> {
    let mut found: BTreeMap<String, Entry> = BTreeMap::new();
    for scope in scopes {
        for (name, tool) in &scope.tools {
            let entry = found.entry(name.clone()).or_default();
            if tool.run.trim().is_empty() {
                continue; // only adds a requirement to an operation declared farther out
            }
            if entry.tool.run.is_empty() {
                (entry.name, entry.tool, entry.source) = (name.clone(), tool.clone(), scope.source);
            } else if entry.tool.run != tool.run {
                entry.hides.push(scope.source);
            }
        }
    }
    found.retain(|_, entry| !entry.tool.run.is_empty());
    for (name, entry) in &mut found {
        let declared = scopes
            .iter()
            .rev()
            .filter_map(|scope| scope.tools.get(name)?.approval(name));
        for need in declared.chain(accepted.get(name).into_iter().flatten().cloned()) {
            if !entry.needs.contains(&need) {
                entry.needs.push(need);
            }
        }
    }
    let names: Vec<String> = found.keys().cloned().collect();
    for entry in found.values_mut() {
        entry.warnings = warnings(entry, &names);
    }
    found
}

fn warnings(entry: &Entry, names: &[String]) -> Vec<String> {
    let tool = &entry.tool;
    let mut out = Vec::new();
    if !tool.kind.is_empty() && !KINDS.contains(&tool.kind.as_str()) {
        out.push(format!(
            "kind {:?} is none of {}",
            tool.kind,
            KINDS.join(", ")
        ));
    }
    if tool.rollback.is_empty() {
        if tool.kind == "release" {
            out.push("a release without `rollback`: nothing says how to undo it".to_string());
        }
    } else if !names.contains(&tool.rollback) {
        out.push(format!("rollback {:?} names no operation", tool.rollback));
    }
    if !entry.needs.is_empty() && simple(&tool.run).is_none() {
        out.push(
            "several commands in one `run`: typed directly they are not recognized as this operation; a script would be"
                .to_string(),
        );
    }
    let unknown: Vec<&str> = tool
        .rest
        .keys()
        .map(String::as_str)
        .filter(|key| *key != "timeout_minutes")
        .collect();
    if !unknown.is_empty() {
        out.push(format!("unknown keys: {}", unknown.join(", ")));
    }
    out
}

/// The one command `run` is, as the gate reads it, with a leading `cd` set aside.
fn simple(run: &str) -> Option<String> {
    let mut rest = shell::parse(run, "", None)
        .into_iter()
        .filter(|segment| segment.name() != "cd");
    match (rest.next(), rest.next()) {
        (Some(only), None) => Some(only.text()).filter(|text| !text.trim().is_empty()),
        _ => None,
    }
}

/// The tripwire of one requirement of operation `name` on the command `run`. `rehearsal` changes nothing and is let
/// through, exactly as written.
fn wire(
    source: &str,
    name: &str,
    about: &str,
    need: &Approval,
    run: &str,
    rehearsal: &str,
) -> Option<Value> {
    let command = simple(run)?;
    let id = util::digest(&format!("{}\0{}\0{command}", need.scenario, need.scope), 6);
    let mut rule = json!({
        "id": format!("{source}:{name}:{id}"),
        "literal": true, // texts to compare, not expressions
        "scenario": need.scenario,
        "scope": need.scope,
        "reason": format!(
            "{} (operation `{name}`, declared to need approval)",
            if about.is_empty() { name } else { about }
        ),
        "command": command,
    });
    if let Some(rehearsal) = simple(rehearsal).filter(|rehearsal| *rehearsal != command) {
        rule["unless"] = json!(rehearsal);
    }
    Some(rule)
}

/// The tripwires of every requirement, on the commands of every file, for a command typed directly.
pub fn rules(project: Option<&Project>, problems: &mut Vec<String>) -> Vec<Value> {
    let config = project.and_then(|project| project.config().ok());
    let accepted = project
        .map(contract::operation_approvals)
        .unwrap_or_default();
    let rehearsals = project.map(contract::rehearsals).unwrap_or_default();
    let pack_accepted = project.map(contract::pack_approvals).unwrap_or_default();
    let pack_rehearsals = project.map(contract::pack_rehearsals).unwrap_or_default();
    let scopes = scopes(project, config, problems);
    let mut out: Vec<Value> = Vec::new();
    for run in &scopes {
        for (name, tool) in &run.tools {
            for scope in scopes.iter().filter(|scope| scope.source != PROJECT) {
                let Some(asks) = scope.tools.get(name) else {
                    continue;
                };
                let need = asks.approval(name);
                out.extend(need.and_then(|need| {
                    wire(
                        scope.source,
                        name,
                        &tool.about,
                        &need,
                        &tool.run,
                        &asks.dry_run,
                    )
                }));
            }
            // The project's file may be an agent's work: its rehearsal counts as the human accepted it.
            let own = rehearsals.get(name).map(String::as_str).unwrap_or_default();
            let rehearsal = if run.source == PROJECT {
                own
            } else {
                &tool.dry_run
            };
            for need in accepted.get(name).into_iter().flatten() {
                out.extend(wire(PROJECT, name, &tool.about, need, &tool.run, rehearsal));
            }
            // What the pack asked for when it was accepted holds, with the rehearsal accepted then, whatever a
            // newer revision says, until the human lets it go.
            let rehearsal = pack_rehearsals
                .get(name)
                .map(String::as_str)
                .unwrap_or_default();
            for need in pack_accepted.get(name).into_iter().flatten() {
                out.extend(wire(PACK, name, &tool.about, need, &tool.run, rehearsal));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(run: &str, scenario: &str) -> Tool {
        Tool {
            run: run.into(),
            scenario: scenario.into(),
            ..Tool::default()
        }
    }

    fn scope(source: &'static str, tools: Vec<(&str, Tool)>) -> Scope {
        Scope {
            source,
            tools: tools
                .into_iter()
                .map(|(name, tool)| (name.to_string(), tool))
                .collect(),
        }
    }

    #[test]
    fn the_nearest_file_says_what_runs_and_requirements_add_up() {
        let found = merge(
            &[
                scope(
                    PROJECT,
                    vec![
                        ("rotate", tool("./mine.sh", "")),
                        ("deploy", tool("", "owner-decision")),
                    ],
                ),
                scope(ENGINEER, vec![("rotate", tool("./rotate.sh", "access"))]),
                scope(
                    ORGANIZATION,
                    vec![
                        ("rotate", tool("./rotate.sh", "data-loss")),
                        ("deploy", tool("org deploy", "")),
                    ],
                ),
            ],
            &BTreeMap::new(),
        );
        let rotate = &found["rotate"];
        assert_eq!(
            (rotate.tool.run.as_str(), rotate.source),
            ("./mine.sh", PROJECT)
        );
        assert_eq!(rotate.scenarios(), ["data-loss", "access"]);
        assert_eq!(rotate.hides, [ENGINEER, ORGANIZATION]);
        assert_eq!(
            (found["deploy"].source, found["deploy"].scenarios()),
            (ORGANIZATION, vec!["owner-decision"])
        );
    }

    #[test]
    fn a_release_says_how_it_is_undone() {
        let release = |rollback: &str| Tool {
            kind: "release".into(),
            rollback: rollback.into(),
            ..tool("ship", "")
        };
        let found = merge(
            &[scope(
                PROJECT,
                vec![
                    ("a", release("")),
                    ("b", release("nowhere")),
                    ("c", release("back")),
                    ("back", tool("undo", "")),
                ],
            )],
            &BTreeMap::new(),
        );
        assert!(found["a"].warnings[0].contains("without `rollback`"));
        assert!(found["b"].warnings[0].contains("names no operation"));
        assert!(found["c"].warnings.is_empty() && found["back"].warnings.is_empty());
    }

    #[test]
    fn several_commands_in_one_line_are_not_one_operation() {
        assert_eq!(
            simple("cd deploy && ./ship.sh --all").as_deref(),
            Some("ship.sh --all")
        );
        assert_eq!(simple("npm ci && ./ship.sh"), None);
    }
}
