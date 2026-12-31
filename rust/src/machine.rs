//! The machine: one installation, a roster of engineers.
//!
//! `~/.harness` — or `$HARNESS_HOME` — is the **machine home**. It holds the roster (`machine.toml`) and one
//! directory per engineer under `engineers/<name>/`. Everything an engineer is — identity, policy,
//! authorization, memory, tasks, evidence — lives in that one directory, and nothing an engineer needs
//! lives in a repository: one engineer works across any number of repositories, and one machine can host
//! as many engineers as there are people to decide for them.
//!
//! Which engineer a process works as is settled in this order: the name it was given (`--engineer`, or
//! `HARNESS_ENGINEER` for the hooks a session starts), the roster's route for the directory it runs in,
//! the roster's default, or — when there is exactly one — that engineer. A machine that has none yet
//! works as [`DEFAULT_NAME`], so the first session needs no ceremony; naming the engineer later gives
//! that same directory an identity. A name that names nobody is an error, never a quiet fall-through to
//! somebody else's authority.
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::bail;
use crate::config::{self, Identity};
use crate::paths;
use crate::util::{self, HarnessError, Result};

pub const ROSTER: &str = "machine.toml";
pub const ENGINEERS: &str = "engineers";
/// The engineer a machine gets when nobody chose a name for it.
pub const DEFAULT_NAME: &str = "default";
/// Where the layout points when no engineer can be settled — a roster that names somebody who is not
/// there, several engineers and no default. Nothing is ever written there on purpose.
pub const NO_ONE: &str = "_none";

const HOME_DIRS: &[&str] = &["memory", "journal", "evidence", "inbox", "projects"];
pub(crate) const LONGEST_NAME: usize = 32;

/// The machine home: `$HARNESS_HOME`, else `~/.harness`. Inside a hook event whose session
/// pointed the hook at its own home ([`crate::gate_home`]), that home's machine home.
pub fn machine_home() -> PathBuf {
    if let Some(home) = crate::gate_home::overridden_machine_home() {
        return home;
    }
    match std::env::var("HARNESS_HOME") {
        Ok(chosen) if !chosen.is_empty() => paths::expand_user(&chosen),
        _ => paths::user_home().join(".harness"),
    }
}

pub fn roster_path() -> PathBuf {
    machine_home().join(ROSTER)
}

pub fn engineers_dir() -> PathBuf {
    machine_home().join(ENGINEERS)
}

pub fn engineer_home(name: &str) -> PathBuf {
    engineers_dir().join(name)
}

/// What this machine calls itself: the host name, without its domain, lower case; empty when the
/// system will not say. It is the machine's own word about itself — nothing checks it, so anything
/// recorded from it is a claim, not proof.
pub fn host_name() -> String {
    let mut buffer = [0u8; 256];
    // SAFETY: the buffer is writable for its whole length, and gethostname terminates what it writes.
    if unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } != 0 {
        return String::new();
    }
    let end = buffer
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(buffer.len());
    String::from_utf8_lossy(&buffer[..end])
        .split('.')
        .next()
        .unwrap_or("")
        .to_lowercase()
}

/// The name an id written into a record gives this machine: [`host_name`], fit for an id, or
/// `unknown-machine` when the system will not say. One function, because an evidence store id and
/// a workspace id can appear in the same record and must call this machine the same thing.
pub fn own_name() -> String {
    match host_name() {
        name if name.trim().is_empty() => "unknown-machine".to_string(),
        name => crate::util::slugify(&name, 32),
    }
}

/// The engineers on this machine, by name: every directory under `engineers/` that holds an `engineer.toml`.
pub fn names() -> Vec<String> {
    let Ok(entries) = fs::read_dir(engineers_dir()) else {
        return Vec::new();
    };
    let mut found: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().join("engineer.toml").is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

/// Who answers where.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Roster {
    /// The engineer that answers wherever no route says otherwise.
    pub default: Option<String>,
    #[serde(default)]
    pub route: Vec<Route>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// A directory tree that belongs to one engineer whatever the default is.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Route {
    pub prefix: String,
    pub engineer: String,
}

/// The roster as written; a machine without one has no default and no routes.
pub fn load_roster() -> Result<Roster> {
    let path = roster_path();
    if !path.is_file() {
        return Ok(Roster::default());
    }
    let text = fs::read_to_string(&path)
        .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
    config::parse_toml(&path, &text).and_then(|object| {
        serde_json::from_value::<Roster>(Value::Object(object))
            .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))
    })
}

/// The name an engineer is known by, or why it cannot be one.
pub fn check_name(name: &str) -> Result<String> {
    let name = name.trim();
    let mut chars = name.chars();
    let plain = name.len() <= LONGEST_NAME
        && chars
            .next()
            .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !plain || name.ends_with('-') || name.contains("--") {
        bail!(
            "an engineer is named in lower-case letters, digits and single dashes, {} characters at most: `{}` is not",
            LONGEST_NAME,
            name
        );
    }
    Ok(name.to_string())
}

fn missing(name: &str) -> HarnessError {
    let found = names();
    HarnessError::with_exit(
        util::EXIT_USAGE,
        format!(
            "no engineer named `{}` on this machine{}",
            name,
            if found.is_empty() {
                String::new()
            } else {
                format!(
                    "; there are: {}",
                    found
                        .iter()
                        .map(|found| format!("`{found}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        ),
    )
}

fn the_one(name: &str) -> Result<String> {
    if engineer_home(name).join("engineer.toml").is_file() {
        Ok(name.to_string())
    } else {
        Err(missing(name))
    }
}

/// The engineer a process running in `cwd` works as, given the name it was told to be.
pub fn resolve(cwd: Option<&Path>, chosen: Option<&str>) -> Result<String> {
    let chosen = chosen
        .map(str::trim)
        .filter(|chosen| !chosen.is_empty())
        .map(str::to_string)
        .or_else(|| {
            std::env::var("HARNESS_ENGINEER")
                .ok()
                .filter(|chosen| !chosen.trim().is_empty())
        });
    if let Some(chosen) = chosen {
        return the_one(chosen.trim());
    }
    let roster = load_roster()?;
    if let Some(here) = cwd
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok())
    {
        let here = util::realpath(&here);
        let mut best: Option<(usize, &str)> = None;
        for route in &roster.route {
            let prefix = util::realpath(&paths::expand_user(&route.prefix));
            if here.starts_with(&prefix)
                && best.is_none_or(|(longest, _)| prefix.components().count() > longest)
            {
                best = Some((prefix.components().count(), route.engineer.as_str()));
            }
        }
        if let Some((_, name)) = best {
            return the_one(name.trim());
        }
    }
    match roster.default.as_deref().map(str::trim).filter(|default| !default.is_empty()) {
        Some(default) => the_one(default),
        None => match names() {
            // Several engineers and nothing that says who: this is the human's choice to make.
            many if many.len() > 1 => Err(HarnessError::with_exit(
                util::EXIT_USAGE,
                format!(
                    "several engineers on this machine and no default: run `harness engineer default <name>` (there are: {})",
                    many.iter().map(|found| format!("`{found}`")).collect::<Vec<_>>().join(", ")
                ),
            )),
            // One engineer, or none yet: the one there is, or the one everybody gets before somebody names it.
            only => Ok(only.first().cloned().unwrap_or_else(|| DEFAULT_NAME.to_string())),
        },
    }
}

/// The engineer this process works as ([`resolve`] for the current directory).
pub fn current() -> Result<String> {
    resolve(None, None)
}

/// The home of the current engineer; [`NO_ONE`]'s when none can be settled.
pub fn home_of_current() -> PathBuf {
    engineer_home(&current().unwrap_or_else(|_| NO_ONE.to_string()))
}

/// The roster as a file: what harness knows, then whatever else was written in it.
pub fn roster_toml(roster: &Roster) -> String {
    let quote = |text: &str| serde_json::to_string(text).expect("a string is always JSON");
    let mut lines = vec![
        "# The roster of this machine: which engineer answers where. One installation, any number of".to_string(),
        "# engineers; each one is a directory under engineers/<name>/ (`harness engineer add <name>`).".to_string(),
        format!("default = {}", quote(roster.default.as_deref().unwrap_or(DEFAULT_NAME))),
    ];
    if !roster.route.is_empty() {
        lines.push(String::new());
        lines.push("# Directory trees that belong to one engineer whatever the default is; the longest prefix wins.".to_string());
        for route in &roster.route {
            lines.push(String::new());
            lines.push("[[route]]".to_string());
            lines.push(format!("prefix = {}", quote(&route.prefix)));
            lines.push(format!("engineer = {}", quote(&route.engineer)));
        }
    }
    for (key, value) in &roster.rest {
        lines.push(String::new());
        lines.push(format!(
            "{} = {}",
            config::toml_key(key),
            config::toml_text(value).expect("a value that was read as TOML writes back")
        ));
    }
    lines.join("\n") + "\n"
}

/// Make an engineer on this machine, or complete one that lost a file. Returns what was done, as lines
/// for the person. The first engineer on a machine becomes the one who answers by default.
pub fn create(name: &str, identity: &Identity, force: bool) -> Result<Vec<String>> {
    let name = check_name(name)?;
    let home = engineer_home(&name);
    let mut done = Vec::new();
    if !home.is_dir() {
        fs::create_dir_all(&home)
            .map_err(|error| HarnessError::new(format!("{}: {}", home.display(), error)))?;
        done.push(format!("created {}", home.display()));
    }
    // Memory, messages and evidence are this user's alone.
    let _ = fs::set_permissions(&home, fs::Permissions::from_mode(0o700));
    for dir in HOME_DIRS {
        fs::create_dir_all(home.join(dir))
            .map_err(|error| HarnessError::new(format!("{}: {}", home.display(), error)))?;
    }
    let mut identity = identity.clone();
    if identity.id.is_empty() {
        identity.id = config::default_engineer_id(if identity.name.is_empty() {
            &name
        } else {
            &identity.name
        });
    }
    identity.id = util::slugify(&identity.id, 48);
    if identity.name.is_empty() {
        identity.name = name.clone();
    }
    let engineer_file = paths::engineer_config_in(&home);
    if engineer_file.is_file() && !force {
        done.push(format!(
            "kept {} (edit it, or pass --force to rewrite it)",
            engineer_file.display()
        ));
    } else {
        util::atomic_write(&engineer_file, &config::engineer_toml(&identity), 0o600)?;
        done.push(format!("wrote {}", engineer_file.display()));
    }
    let policy_file = home.join("policy.toml");
    if !policy_file.is_file() {
        // The overlay with its examples commented out — not the built-in rules, which are compiled in
        // and must stay one copy that every engineer gets the same.
        util::atomic_write(&policy_file, crate::auth::POLICY_TEMPLATE, 0o600)?;
        done.push(format!(
            "wrote {} (the authorization policy; everything in it is optional)",
            policy_file.display()
        ));
    }
    let mut roster = load_roster()?;
    // Whoever already answers by default keeps doing so; the first engineer is whoever comes next.
    let settled = roster
        .default
        .as_deref()
        .map(str::trim)
        .filter(|default| !default.is_empty());
    if !matches!(settled, Some(current) if the_one(current).is_ok()) {
        roster.default = Some(name.clone());
        util::atomic_write(&roster_path(), &roster_toml(&roster), 0o644)?;
        done.push(format!("`{name}` answers by default on this machine"));
    }
    config::forget();
    Ok(done)
}

/// Take an engineer off this machine: their whole directory — tasks, handoffs, evidence, memory,
/// the record of approvals — and the routes that sent work to them. The one who answers by default
/// stays while another engineer could take that place: make another the default first. Returns
/// what was removed, as lines for the person.
pub fn remove(name: &str) -> Result<Vec<String>> {
    let name = the_one(name.trim())?;
    let mut roster = load_roster()?;
    let default = roster
        .default
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if default == name && names().iter().any(|other| other != &name) {
        bail!(
            "`{name}` answers by default on this machine: make another engineer the default first (`harness \
             engineer default <name>`)"
        );
    }
    let home = engineer_home(&name);
    let routes: Vec<String> = roster
        .route
        .iter()
        .filter(|route| route.engineer.trim() == name)
        .map(|route| route.prefix.clone())
        .collect();
    roster.route.retain(|route| route.engineer.trim() != name);
    if default == name {
        roster.default = None;
    }
    if !routes.is_empty() || default == name {
        util::atomic_write(&roster_path(), &roster_toml(&roster), 0o644)?;
    }
    fs::remove_dir_all(&home)
        .map_err(|error| HarnessError::new(format!("{}: {}", home.display(), error)))?;
    config::forget();
    let mut done = vec![format!("removed {}", home.display())];
    for prefix in routes {
        done.push(format!("no route sends {prefix} to `{name}` any more"));
    }
    Ok(done)
}

/// Make an existing engineer the one who answers by default.
pub fn set_default(name: &str) -> Result<()> {
    let name = the_one(name.trim())?;
    let mut roster = load_roster()?;
    if roster.default.as_deref() == Some(name.as_str()) {
        return Ok(());
    }
    roster.default = Some(name.clone());
    util::atomic_write(&roster_path(), &roster_toml(&roster), 0o644)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Env, Home};

    // The environment and the machine home are process-wide: every test here holds the one lock, in `testutil`.

    #[test]
    fn a_name_is_lower_case_letters_digits_and_single_dashes() {
        assert_eq!(check_name(" zoe-42 ").unwrap(), "zoe-42");
        for bad in [
            "",
            "Zoe",
            "zoe_",
            "zoe--x",
            "zoe-",
            "-zoe",
            "a b",
            " Zoe".trim(),
        ] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
        assert!(check_name(&"a".repeat(LONGEST_NAME + 1)).is_err());
    }

    #[test]
    fn the_first_engineer_answers_by_default_and_gets_its_files() {
        let scratch = util::TempDir::new("machine-").unwrap();
        let machine = scratch.path().join("machine");
        let _home = Env::set(&[
            ("HARNESS_HOME", machine.to_str().unwrap()),
            ("HARNESS_ENGINEER", ""),
        ]);
        let done = create(
            DEFAULT_NAME,
            &Identity {
                name: "Zoë".to_string(),
                ..Identity::default()
            },
            false,
        )
        .unwrap()
        .join("\n");
        for dir in HOME_DIRS {
            assert!(
                machine
                    .join(ENGINEERS)
                    .join(DEFAULT_NAME)
                    .join(dir)
                    .is_dir(),
                "{dir}"
            );
        }
        assert_eq!(current().unwrap(), DEFAULT_NAME);
        assert_eq!(
            home_of_current(),
            machine.join(ENGINEERS).join(DEFAULT_NAME)
        );
        assert!(done.contains("`default` answers by default"));
        assert!(done.contains("wrote ") && done.contains("policy.toml"));
        let identity = config::load_engineer().unwrap().engineer;
        assert_eq!(identity.name, "Zoë");
        assert!(!identity.id.is_empty());
        assert!(roster_path().is_file());
    }

    #[test]
    fn a_second_engineer_does_not_take_the_default_away() {
        let scratch = util::TempDir::new("machine-").unwrap();
        let machine = scratch.path().join("machine");
        let _home = Env::set(&[
            ("HARNESS_HOME", machine.to_str().unwrap()),
            ("HARNESS_ENGINEER", ""),
        ]);
        create("first", &Identity::default(), false).unwrap();
        let done = create("second", &Identity::default(), false)
            .unwrap()
            .join("\n");
        assert!(!done.contains("answers by default"), "{done}");
        assert_eq!(names(), vec!["first", "second"]);
        assert_eq!(current().unwrap(), "first");
        set_default("second").unwrap();
        assert_eq!(load_roster().unwrap().default.as_deref(), Some("second"));
        assert_eq!(resolve(None, Some("first")).unwrap(), "first");
        assert!(set_default("nobody").is_err());
    }

    #[test]
    fn a_route_decides_for_its_directories_and_the_longest_prefix_wins() {
        let scratch = util::TempDir::new("machine-").unwrap();
        let machine = scratch.path().join("machine");
        let _home = Env::set(&[
            ("HARNESS_HOME", machine.to_str().unwrap()),
            ("HARNESS_ENGINEER", ""),
        ]);
        create("generalist", &Identity::default(), false).unwrap();
        create("hotel", &Identity::default(), false).unwrap();
        create("hotel-fe", &Identity::default(), false).unwrap();
        let mut roster = load_roster().unwrap();
        roster.route = vec![
            Route {
                prefix: scratch
                    .path()
                    .join("work/hotel")
                    .to_string_lossy()
                    .into_owned(),
                engineer: "hotel".to_string(),
            },
            Route {
                prefix: scratch
                    .path()
                    .join("work/hotel/fe")
                    .to_string_lossy()
                    .into_owned(),
                engineer: "nobody".to_string(),
            },
        ];
        util::atomic_write(&roster_path(), &roster_toml(&roster), 0o644).unwrap();
        let work = scratch.path().join("work");
        assert_eq!(resolve(Some(&work), None).unwrap(), "generalist");
        assert_eq!(
            resolve(Some(&work.join("hotel/be/apps/x")), None).unwrap(),
            "hotel"
        );
        // Component-wise: `hotel-other` is not inside `hotel`.
        assert_eq!(
            resolve(Some(&work.join("hotel-other")), None).unwrap(),
            "generalist"
        );
        // A longer route that names nobody is a mistake to report, not to step over.
        let error = resolve(Some(&work.join("hotel/fe/src")), None).unwrap_err();
        assert!(
            error.message.contains("no engineer named `nobody`"),
            "{}",
            error.message
        );
        assert_eq!(error.exit_code, util::EXIT_USAGE);
        assert_eq!(
            resolve(Some(&work.join("hotel/fe/src")), Some("hotel-fe")).unwrap(),
            "hotel-fe"
        );
    }

    #[test]
    fn the_environment_names_the_engineer_for_the_hooks_a_session_starts() {
        let scratch = util::TempDir::new("machine-").unwrap();
        let machine = scratch.path().join("machine");
        let machine_env = [("HARNESS_HOME", machine.to_str().unwrap())];
        {
            let _home = Env::set(&[
                ("HARNESS_HOME", machine.to_str().unwrap()),
                ("HARNESS_ENGINEER", " second "),
            ]);
            create("first", &Identity::default(), false).unwrap();
            create("second", &Identity::default(), false).unwrap();
            assert_eq!(current().unwrap(), "second");
            assert_eq!(
                resolve(Some(scratch.path()), Some("first")).unwrap(),
                "first",
                "a name given outranks the environment"
            );
        }
        let mut home = Env::set(&machine_env);
        assert_eq!(
            current().unwrap(),
            "first",
            "without the variable the roster's default answers"
        );
        home.set_more("HARNESS_ENGINEER", "ghost");
        let error = current().unwrap_err();
        assert!(
            error.message.contains("`ghost`") && error.message.contains("`first`, `second`"),
            "{}",
            error.message
        );
        assert_eq!(error.exit_code, util::EXIT_USAGE);
        assert_eq!(home_of_current(), machine.join(ENGINEERS).join(NO_ONE));
    }

    #[test]
    fn a_machine_without_engineers_works_as_the_one_everybody_gets_first() {
        let scratch = util::TempDir::new("machine-").unwrap();
        let machine = scratch.path().join("machine");
        let _home = Env::set(&[
            ("HARNESS_HOME", machine.to_str().unwrap()),
            ("HARNESS_ENGINEER", ""),
        ]);
        assert_eq!(current().unwrap(), DEFAULT_NAME);
        assert_eq!(
            home_of_current(),
            machine.join(ENGINEERS).join(DEFAULT_NAME)
        );
        assert!(names().is_empty(), "nothing was created by asking");
        assert!(!machine.exists());
        // Naming the engineer later gives the same directory its identity and keeps what was written there.
        fs::create_dir_all(home_of_current().join("journal")).unwrap();
        fs::write(home_of_current().join("journal/2026-12.jsonl"), "{}\n").unwrap();
        create(DEFAULT_NAME, &Identity::default(), false).unwrap();
        assert_eq!(
            home_of_current(),
            machine.join(ENGINEERS).join(DEFAULT_NAME)
        );
        assert_eq!(
            fs::read_to_string(home_of_current().join("journal/2026-12.jsonl")).unwrap(),
            "{}\n"
        );
    }

    #[test]
    fn several_engineers_and_no_default_is_the_humans_choice_to_make() {
        let mut home = Home::new("machine-");
        create("a", &Identity::default(), false).unwrap();
        create("b", &Identity::default(), false).unwrap();
        assert_eq!(current().unwrap(), "a", "the first one is the default");
        fs::remove_file(roster_path()).unwrap();
        let error = current().unwrap_err();
        assert!(
            error.message.contains("`a`, `b`")
                && error.message.contains("harness engineer default"),
            "{}",
            error.message
        );
        assert_eq!(error.exit_code, util::EXIT_USAGE);
        assert_eq!(
            home_of_current(),
            home.machine().join(ENGINEERS).join(NO_ONE)
        );
        home.set_more("HARNESS_ENGINEER", "b");
        assert_eq!(
            current().unwrap(),
            "b",
            "a name given settles it whatever the roster says"
        );
    }

    #[test]
    fn a_broken_roster_is_reported_and_unknown_keys_survive_a_rewrite() {
        let home = Home::new("machine-");
        assert_eq!(
            home.engineer(),
            home.machine().join(ENGINEERS).join(DEFAULT_NAME)
        );
        util::atomic_write(&roster_path(), "default = [", 0o644).unwrap();
        assert!(load_roster().is_err());
        util::atomic_write(&roster_path(), "default = \"default\"\nowner = \"team-x\"\n[[route]]\nprefix = \"/srv\"\nengineer = \"default\"\n", 0o644).unwrap();
        let roster = load_roster().unwrap();
        assert_eq!(
            roster.rest.get("owner").and_then(Value::as_str),
            Some("team-x")
        );
        assert_eq!(roster.route.len(), 1);
        let text = roster_toml(&roster);
        assert!(
            text.contains("owner = \"team-x\"") && text.contains("[[route]]"),
            "{text}"
        );
        assert_eq!(
            load_roster().unwrap(),
            roster,
            "what was read is what was written"
        );
    }

    #[test]
    fn creating_twice_keeps_the_edited_file_unless_forced() {
        let home = Home::new("machine-");
        create(DEFAULT_NAME, &Identity::default(), false).unwrap();
        let file = home
            .machine()
            .join(ENGINEERS)
            .join(DEFAULT_NAME)
            .join("engineer.toml");
        let edited = fs::read_to_string(&file).unwrap() + "\n[extra]\nnote = \"mine\"\n";
        fs::write(&file, &edited).unwrap();
        let kept = create(DEFAULT_NAME, &Identity::default(), false)
            .unwrap()
            .join("\n");
        assert!(kept.contains("kept"), "{kept}");
        assert_eq!(fs::read_to_string(&file).unwrap(), edited);
        let forced = create(
            DEFAULT_NAME,
            &Identity {
                name: "Again".to_string(),
                ..Identity::default()
            },
            true,
        )
        .unwrap()
        .join("\n");
        assert!(forced.contains("wrote"), "{forced}");
        assert_eq!(config::load_engineer().unwrap().engineer.name, "Again");
        assert!(create("Bad Name", &Identity::default(), false).is_err());
    }
}
