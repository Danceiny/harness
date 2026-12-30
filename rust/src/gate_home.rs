//! Which engineer home the stop gate reads (issue #454).
//!
//! A session that follows `AGENTS.md` exports `HARNESS_HOME=<a temporary directory>` per command.
//! The agent's stop hook runs in the agent's own long-lived process, where `HARNESS_HOME` is unset
//! (or is a decoy), so by default it reads the default home (`~/.harness/engineers/<name>`) and
//! reports "no task" or "no run recorded" for records that live in the session's temporary home.
//!
//! Shape: a session points the gate at the home it is using. Any harness command running in an
//! adopted checkout with a non-default `HARNESS_HOME` and a session (`HARNESS_SESSION`, else the
//! agent session noted by a session-start hook) writes:
//!
//! * a **pointer** at `<checkout>/.harness/local/gate-home/<session>.json` — per checkout and
//!   session, never committed (`harness init` ignores `local/`). The repository can write it, so
//!   the hook treats it as untrusted input;
//! * a **binding** at `<engineer home>/gate-home/<checkout>/<session>.json` — inside the pointed-to
//!   home, written by the same command, naming the same home, machine home, project id, checkout
//!   digest, root and session.
//!
//! The hook honors the pointer only when the two agree field for field, the pointed-to directory
//! is a real engineer home (`<machine home>/engineers/<name>/engineer.toml`), neither the home nor
//! the machine home is or lies inside the default `~/.harness`, and neither lies inside the
//! checkout itself (so a repository cannot plant a fake "home" it wrote). A forged pointer in an
//! untrusted repository therefore cannot redirect the gate to the human's default home, to another
//! project's home (project id, checkout digest or binding differ), or to an arbitrary directory.
//! A pointer is per checkout and per session: it never names another project's home.
//!
//! When a pointer is honored the hook runs its whole event with that engineer home, as a command
//! with `HARNESS_HOME` would, and carries the session's state file over once if the home it was
//! reading until then already held one. With no pointer, the home is `machine::home_of_current()`
//! exactly as before; a negative answer from the stop gate names the home it read and whether a
//! pointer was refused, so a mismatch is visible instead of silent.
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::machine;
use crate::paths::{self, Project};
use crate::tasks;
use crate::util;

pub const SCHEMA: &str = "harness.gate-home/v1";
/// Relative to a checkout's `.harness`: per-checkout runtime state, never committed.
pub const POINTER_DIR: &str = "local/gate-home";
/// Inside the engineer home: the trusted half of a pointer.
pub const BINDING_DIR: &str = "gate-home";

/// The machine and engineer homes a hook event reads, while a pointer is in force: exactly what
/// `HARNESS_HOME=<machine>` and `engineers/default` would name for an ordinary command.
#[derive(Debug, Clone)]
struct Homes {
    machine: PathBuf,
    engineer: PathBuf,
}

thread_local! {
    /// The homes this hook event is reading, while a pointer is in force.
    static OVERRIDE: RefCell<Option<Homes>> = const { RefCell::new(None) };
    /// A sentence naming the home the hook read and how it came to read it; empty when the hook's
    /// own environment named the home the long-standing way (no pointer in play).
    static NOTE: RefCell<String> = const { RefCell::new(String::new()) };
    /// Whether a pointer in the checkout was in play (honoured or refused): a prompt line says
    /// which home was read; with no pointer the prompt line is what it always was.
    static IN_PLAY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The engineer home in force for this hook event, when a pointer was honored.
pub fn overridden() -> Option<PathBuf> {
    OVERRIDE.with(|home| home.borrow().as_ref().map(|homes| homes.engineer.clone()))
}

/// The machine home in force for this hook event, when a pointer was honored.
pub fn overridden_machine_home() -> Option<PathBuf> {
    OVERRIDE.with(|home| home.borrow().as_ref().map(|homes| homes.machine.clone()))
}

/// A sentence naming the home the stop gate read and how it came to read it; empty when the
/// hook's own `HARNESS_HOME` decided it and there was no pointer to refuse.
pub fn source_note() -> String {
    NOTE.with(|note| note.borrow().clone())
}

/// Whether there is a note to add to a refusal: the home the stop gate read, and how.
pub fn has_source_note() -> bool {
    !NOTE.with(|note| note.borrow().is_empty())
}

/// Whether a pointer in the checkout was in play (honoured or refused), so a prompt line says
/// which home was read.
pub fn pointer_in_play() -> bool {
    IN_PLAY.with(|flag| flag.get())
}

/// The default machine home: `$HOME/.harness`, whatever `HARNESS_HOME` says.
fn default_machine_home() -> PathBuf {
    paths::user_home().join(".harness")
}

/// Whether the checkout ignores `.harness/local/` (written by `harness init`), so the pointer is
/// never an uncommitted file in a repository that would otherwise fail its committed checks.
fn local_ignored(project: &Project) -> bool {
    fs::read_to_string(project.dir().join(".gitignore"))
        .map(|text| text.lines().any(|line| line.trim() == "local/"))
        .unwrap_or(false)
}

fn record_value(project: &Project, machine_home: &Path, home: &Path, session: &str) -> Value {
    json!({
        "schema": SCHEMA,
        "home": util::realpath(home).to_string_lossy(),
        "machine_home": util::realpath(machine_home).to_string_lossy(),
        "project": project.id(),
        "checkout": paths::checkout(&project.root),
        "root": util::realpath(&project.root).to_string_lossy(),
        "session": session,
    })
}

fn pointer_at(project: &Project, session: &str) -> PathBuf {
    project
        .local_dir()
        .join("gate-home")
        .join(format!("{}.json", tasks::normalize_session(session)))
}

fn binding_at(home: &Path, checkout: &str, session: &str) -> PathBuf {
    home.join(BINDING_DIR)
        .join(checkout)
        .join(format!("{}.json", tasks::normalize_session(session)))
}

/// The session this command runs in: `HARNESS_SESSION`, else the nearest agent process noted at
/// session start (the fallback `worker use`, `issue publish` and `moves` use, for a tool that does
/// not carry the session into its shells); normalized, empty outside a session.
fn current_session() -> String {
    let current = tasks::current_session();
    if !current.is_empty() {
        return current;
    }
    // Only a command that is already in a non-default home, an adopted checkout and a session
    // worth pointing at gets here, so the process-table walk is paid only when it can write.
    crate::auth::noted_session().map_or_else(String::new, |(_, session)| {
        tasks::normalize_session(&session)
    })
}

/// Record the home a command is using, when `HARNESS_HOME` is set to a non-default machine home
/// and the command runs inside a session in an adopted checkout. Best-effort: never fails the
/// command, and never writes to the default home.
pub fn record_current() {
    // In the unit tests the running program is the tests, and their working directory is the
    // real checkout: a case that sets a scratch home and session must not leave a pointer in it.
    #[cfg(test)]
    return;
    #[cfg(not(test))]
    {
        // Only a command that wrote records under the engineer home points the gate at it: a command
        // that only reads leaves the home and the checkout untouched (rsi-014's read-only queue).
        if !util::wrote_engineer_home() {
            return;
        }
        let Ok(chosen) = std::env::var("HARNESS_HOME") else {
            return;
        };
        if chosen.trim().is_empty() {
            return;
        }
        let machine_home = util::realpath(&machine::machine_home());
        if machine_home == util::realpath(&default_machine_home()) {
            return;
        }
        let home = paths::home();
        // Only a real engineer home is worth pointing at; the hook would refuse anything else.
        if !home.join("engineer.toml").is_file() {
            return;
        }
        let Some(project) = paths::find_project(None) else {
            return;
        };
        if !project.initialized() || !local_ignored(&project) {
            return;
        }
        let session = current_session();
        if session.is_empty() {
            return;
        }
        let _ = record(&project, &machine_home, &home, &session);
    }
}

fn record(project: &Project, machine_home: &Path, home: &Path, session: &str) -> util::Result<()> {
    let value = record_value(project, machine_home, home, session);
    let binding = binding_at(home, &paths::checkout(&project.root), session);
    // Both files are small and rewritten only when what they say changes: a read command should
    // not rewrite them on every call.
    let unchanged = |path: &Path| {
        util::read_json(path)
            .ok()
            .flatten()
            .is_some_and(|held| held == value)
    };
    let pointer = pointer_at(project, session);
    if !unchanged(&binding) {
        util::write_json(&binding, &value, util::PRIVATE_MODE)?;
    }
    if !unchanged(&pointer) {
        util::write_json(&pointer, &value, util::DEFAULT_MODE)?;
    }
    Ok(())
}

/// What the hook decided, kept in words for a negative answer.
enum Choice {
    /// `HARNESS_HOME` is in the hook's own environment: as before.
    #[allow(dead_code)]
    Environment,
    /// No pointer: the default home stands (with `HARNESS_HOME` unset).
    Default,
    /// A pointer was validated and is in force.
    Pointed,
    /// A pointer was present and refused; why.
    Refused(String),
}

fn note_for(choice: &Choice, home: &Path) -> String {
    let shown = home.display();
    match choice {
        Choice::Environment => String::new(),
        Choice::Pointed => format!(
            "The stop gate read its records from {shown} (pointed there by .harness/{POINTER_DIR}/; \
             HARNESS_HOME is not set in the hook's environment)."
        ),
        Choice::Default => format!(
            "The stop gate read its records from {shown} (HARNESS_HOME is not set in the hook's \
             environment, so this is the default home)."
        ),
        Choice::Refused(why) => format!(
            "The stop gate read its records from {shown} (HARNESS_HOME is not set in the hook's \
             environment, so this is the default home; the pointer in .harness/{POINTER_DIR}/ was \
             ignored: {why})."
        ),
    }
}

fn text_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn same_path(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && util::realpath(Path::new(a)) == util::realpath(Path::new(b))
}

fn inside(path: &Path, root: &Path) -> bool {
    path.starts_with(root)
}

/// Validate a pointer read from the checkout against the binding in the home it names.
/// `Ok(homes)` are the machine and engineer homes to read; `Err(why)` says why the pointer was refused.
fn validate(
    project: &Project,
    session: &str,
    pointer: &Value,
) -> std::result::Result<Homes, String> {
    if text_of(pointer, "schema") != SCHEMA {
        return Err("unknown schema".to_string());
    }
    let home_text = text_of(pointer, "home");
    let machine_text = text_of(pointer, "machine_home");
    if home_text.is_empty() || machine_text.is_empty() {
        return Err("it names no home".to_string());
    }
    let home = util::realpath(Path::new(&home_text));
    let machine_home = util::realpath(Path::new(&machine_text));
    // A real engineer home: `<machine home>/engineers/<name>/engineer.toml`.
    let named_ok = home.join("engineer.toml").is_file()
        && home
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == "engineers")
        && home.parent().and_then(Path::parent) == Some(machine_home.as_path());
    if !named_ok {
        return Err(format!("{} is not an engineer home", home.display()));
    }
    // Never the default machine home: a repository-writable pointer must not switch the gate to
    // the human's real `~/.harness` (or to anything inside it).
    let default = util::realpath(&default_machine_home());
    if machine_home == default || inside(&home, &default) || inside(&machine_home, &default) {
        return Err(format!(
            "{} is the default home, which a repository pointer may not name",
            home.display()
        ));
    }
    if machine_home == util::realpath(&paths::user_home()) {
        return Err("a machine home that is the user's home directory is refused".to_string());
    }
    // A repository can write inside its own checkout; a home it wrote there is no engineer home.
    let root = util::realpath(&project.root);
    if inside(&home, &root) || inside(&machine_home, &root) {
        return Err("a home inside the checkout is refused".to_string());
    }
    if let Ok(Some(repo)) = crate::gitdir::of(&root) {
        let own = util::realpath(&repo.own);
        let common = util::realpath(&repo.common);
        for place in [own, common] {
            if inside(&home, &place) || inside(&machine_home, &place) {
                return Err("a home inside the repository's git directory is refused".to_string());
            }
        }
    }
    let project_id = project.id();
    let checkout = paths::checkout(&project.root);
    if text_of(pointer, "project") != project_id {
        return Err(format!(
            "it names project `{}`, this checkout is `{project_id}`",
            text_of(pointer, "project")
        ));
    }
    if text_of(pointer, "checkout") != checkout {
        return Err(format!(
            "it names checkout `{}`, this checkout is `{checkout}`",
            text_of(pointer, "checkout")
        ));
    }
    if !same_path(&text_of(pointer, "root"), &root.to_string_lossy()) {
        return Err(format!("it names another root than {}", root.display()));
    }
    let asked = tasks::normalize_session(session);
    let named_session = tasks::normalize_session(&text_of(pointer, "session"));
    if named_session.is_empty() || named_session != asked {
        return Err(format!(
            "it was recorded by session `{named_session}`, this is `{asked}`"
        ));
    }
    // The trusted half: a binding inside the pointed-to home, written there by the same command.
    let binding_path = binding_at(&home, &checkout, &named_session);
    let binding = util::read_json(&binding_path)
        .ok()
        .flatten()
        .ok_or_else(|| format!("{} holds no binding for this checkout", home.display()))?;
    for key in ["project", "checkout", "session"] {
        if text_of(pointer, key) != text_of(&binding, key) {
            return Err(format!(
                "the binding in {} does not match it on `{key}`",
                home.display()
            ));
        }
    }
    for key in ["home", "machine_home", "root"] {
        if !same_path(&text_of(pointer, key), &text_of(&binding, key)) {
            return Err(format!(
                "the binding in {} does not match it on `{key}`",
                home.display()
            ));
        }
    }
    Ok(Homes {
        machine: machine_home,
        engineer: home,
    })
}

/// Holds the override for one hook event and restores the previous state when dropped. It must
/// live until the event has finished, since every read and write of the hook goes through
/// [`paths::home`].
pub struct HookHome {
    restore: bool,
    previous_override: Option<Homes>,
    previous_note: String,
    previous_in_play: bool,
}

impl Drop for HookHome {
    fn drop(&mut self) {
        if self.restore {
            OVERRIDE.with(|slot| *slot.borrow_mut() = self.previous_override.take());
            NOTE.with(|note| *note.borrow_mut() = std::mem::take(&mut self.previous_note));
            IN_PLAY.with(|flag| flag.set(self.previous_in_play));
        }
    }
}

fn enter_plain(note: String, homes: Option<Homes>) -> HookHome {
    let previous_note = NOTE.with(|slot| std::mem::replace(&mut *slot.borrow_mut(), note));
    let previous_in_play = IN_PLAY.with(|flag| flag.replace(false));
    let previous_override = match homes {
        Some(homes) => OVERRIDE.with(|slot| slot.replace(Some(homes))),
        None => None,
    };
    HookHome {
        restore: true,
        previous_override,
        previous_note,
        previous_in_play,
    }
}

fn enter_in_play(note: String) -> HookHome {
    let previous_note = NOTE.with(|slot| std::mem::replace(&mut *slot.borrow_mut(), note));
    let previous_in_play = IN_PLAY.with(|flag| flag.replace(true));
    HookHome {
        restore: true,
        previous_override: None,
        previous_note,
        previous_in_play,
    }
}

/// Carry the session's state file over from the home this hook was reading to the pointed-to
/// home, once, if the pointed home does not hold one yet: the session's start/prompt counters
/// keep working across the switch.
fn carry_session_state(project: &Project, session: &str, from: &Path, to: &Path) {
    let asked = tasks::normalize_session(session);
    if asked.is_empty() {
        return;
    }
    let file = |home: &Path| {
        home.join("sessions")
            .join(project.id())
            .join(format!("{asked}.json"))
    };
    let source = file(from);
    let target = file(to);
    if source == target || !source.is_file() || target.exists() {
        return;
    }
    if let Some(parent) = target.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::copy(&source, &target);
}

/// Switch the home of one hook event to the one the session pointed at, when it is valid, and
/// record in words which home the event reads. Called once per event (and again when a tool call
/// lands in another checkout), before anything reads the home; the returned guard must live until
/// the event has finished.
pub fn for_hook(project: &Project, session: &str) -> HookHome {
    // `HARNESS_HOME` in the hook's own environment is the long-standing answer from the
    // environment the agent tool was started from: it wins over any repository pointer, and no
    // note is added (the behavior before this module is the behavior with the variable set).
    if std::env::var("HARNESS_HOME").is_ok_and(|value| !value.is_empty()) {
        return enter_plain(String::new(), None);
    }
    // No pointer to read: the default home stands, and a negative answer names it.
    let plain = || {
        let home = paths::home();
        enter_plain(note_for(&Choice::Default, &home), None)
    };
    if !project.initialized() {
        return plain();
    }
    let asked = tasks::normalize_session(session);
    let pointer_path = if asked.is_empty() {
        PathBuf::new()
    } else {
        pointer_at(project, &asked)
    };
    if pointer_path.as_os_str().is_empty() || !pointer_path.is_file() {
        return plain();
    }
    let parsed = fs::read_to_string(&pointer_path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let Some(pointer) = parsed else {
        let home = paths::home();
        return enter_in_play(note_for(
            &Choice::Refused("it is not valid JSON".to_string()),
            &home,
        ));
    };
    match validate(project, &asked, &pointer) {
        Ok(homes) => {
            let before = paths::home();
            if before != homes.engineer {
                carry_session_state(project, &asked, &before, &homes.engineer);
            }
            let shown = homes.engineer.clone();
            let previous_note = NOTE.with(|slot| {
                std::mem::replace(&mut *slot.borrow_mut(), note_for(&Choice::Pointed, &shown))
            });
            let previous_in_play = IN_PLAY.with(|flag| flag.replace(true));
            let previous_override = OVERRIDE.with(|slot| slot.replace(Some(homes)));
            HookHome {
                restore: true,
                previous_override,
                previous_note,
                previous_in_play,
            }
        }
        Err(why) => {
            let home = paths::home();
            enter_in_play(note_for(&Choice::Refused(why), &home))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn adopt(path: &Path) {
        fs::create_dir_all(path.join(".harness")).unwrap();
        fs::write(
            path.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n",
        )
        .unwrap();
        fs::write(path.join(".harness/.gitignore"), "local/\n").unwrap();
        util::capture(
            &util::strings(&["git", "init", "-q", "-b", "main"]),
            path,
            util::GIT_TIMEOUT,
            &[],
        );
    }

    /// A machine home (the session's `HARNESS_HOME`) and a user home with a default engineer home
    /// under it, both inside `dir`, so no test touches the real `~/.harness`.
    fn worlds(dir: &Path, name: &str) -> (PathBuf, PathBuf) {
        let machine = dir.join(name).join("machine");
        let user = dir.join(name).join("user");
        let session_engineer = machine.join("engineers/default");
        let default_engineer = user.join(".harness/engineers/default");
        for engineer in [&session_engineer, &default_engineer] {
            fs::create_dir_all(engineer).unwrap();
            fs::write(
                engineer.join("engineer.toml"),
                format!("[engineer]\nid = \"{}\"\n", name),
            )
            .unwrap();
        }
        (machine, user)
    }

    #[test]
    fn a_recorded_home_is_read_only_when_pointer_and_binding_agree() {
        let mut home = Home::new("gate-home-");
        let dir = util::TempDir::new("gate-repo-").unwrap();
        let (machine, user) = worlds(dir.path(), "demo");
        let root = dir.path().join("repo");
        adopt(&root);
        let project = Project::new(&root);
        let session_home = machine.join("engineers/default");
        record(&project, &machine, &session_home, "S1").unwrap();
        // No hook environment HARNESS_HOME: the pointer decides.
        home.set_more("HARNESS_HOME", "");
        home.set_more("HOME", user.to_str().unwrap());
        let guard = for_hook(&project, "S1");
        assert_eq!(
            util::realpath(&paths::home()),
            util::realpath(&session_home)
        );
        assert!(source_note().contains("pointed there"), "{}", source_note());
        drop(guard);
        let other = for_hook(&project, "S2");
        assert_eq!(
            util::realpath(&paths::home()),
            util::realpath(&user.join(".harness/engineers/default"))
        );
        assert!(source_note().contains("default home"), "{}", source_note());
        assert!(!source_note().contains("ignored"), "{}", source_note());
        drop(other);
        // `HARNESS_HOME` in the hook's own environment wins over any pointer, with no note added.
        home.set_more("HARNESS_HOME", user.join(".harness").to_str().unwrap());
        let env_hook = for_hook(&project, "S1");
        assert_eq!(
            util::realpath(&paths::home()),
            util::realpath(&user.join(".harness/engineers/default"))
        );
        assert!(source_note().is_empty(), "{}", source_note());
        drop(env_hook);
    }

    #[test]
    fn a_pointer_from_another_checkout_or_naming_the_default_home_is_refused() {
        let mut home = Home::new("gate-home-foreign-");
        let dir = util::TempDir::new("gate-repo-").unwrap();
        let (machine, user) = worlds(dir.path(), "foreign");
        let first = dir.path().join("one/repo");
        let second = dir.path().join("two/repo");
        adopt(&first);
        adopt(&second);
        let session_home = machine.join("engineers/default");
        record(&Project::new(&first), &machine, &session_home, "S1").unwrap();
        home.set_more("HARNESS_HOME", "");
        home.set_more("HOME", user.to_str().unwrap());
        let project = Project::new(&second);
        // A second checkout copies the first checkout's pointer; no binding for its checkout exists.
        let borrowed = fs::read_to_string(first.join(".harness/local/gate-home/S1.json")).unwrap();
        let stolen: Value = serde_json::from_str(&borrowed).unwrap();
        let err = validate(&project, "S1", &stolen).unwrap_err();
        assert!(
            err.contains("two/repo") || err.contains("binding") || err.contains("checkout"),
            "{err}"
        );
        let guard = for_hook(&project, "S1");
        assert_eq!(
            util::realpath(&paths::home()),
            util::realpath(&user.join(".harness/engineers/default"))
        );
        drop(guard);
        // A forged pointer naming the default home is refused, even with a planted binding there.
        let default_machine = user.join(".harness");
        let default_home = default_machine.join("engineers/default");
        let forged = json!({
            "schema": SCHEMA,
            "home": default_home.to_string_lossy(),
            "machine_home": default_machine.to_string_lossy(),
            "project": "demo",
            "checkout": paths::checkout(&second),
            "root": util::realpath(&second).to_string_lossy(),
            "session": "S1",
        });
        util::write_json(
            &binding_at(&default_home, &paths::checkout(&second), "S1"),
            &forged,
            util::PRIVATE_MODE,
        )
        .unwrap();
        let err = validate(&project, "S1", &forged).unwrap_err();
        assert!(err.contains("default home"), "{err}");
        // A fake "home" planted inside the checkout is refused.
        let fake_machine = second.join("fake-machine");
        let fake_home = fake_machine.join("engineers/default");
        fs::create_dir_all(&fake_home).unwrap();
        fs::write(fake_home.join("engineer.toml"), "[engineer]\nid = \"x\"\n").unwrap();
        let planted = json!({
            "schema": SCHEMA,
            "home": fake_home.to_string_lossy(),
            "machine_home": fake_machine.to_string_lossy(),
            "project": "demo",
            "checkout": paths::checkout(&second),
            "root": util::realpath(&second).to_string_lossy(),
            "session": "S1",
        });
        util::write_json(
            &binding_at(&fake_home, &paths::checkout(&second), "S1"),
            &planted,
            util::PRIVATE_MODE,
        )
        .unwrap();
        let err = validate(&project, "S1", &planted).unwrap_err();
        assert!(err.contains("inside the checkout"), "{err}");
    }
}
