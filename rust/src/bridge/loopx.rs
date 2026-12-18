//! LoopX bridge: long-running work that outlives a session.
//!
//! harness keeps an agent honest *inside* a session (the stop gate) and can hold a
//! simple outer loop itself (`harness drive`). LoopX is a durable long-running-goal
//! engine: goals, todos, heartbeats, quota. Where it is installed, a harness task
//! can be pushed into a LoopX goal as a todo whose completion is validated by the
//! task's own Definition of Done — so LoopX keeps waking an agent on the task, and
//! cannot mark it complete until `harness dod check` passes.
//!
//! The bridge is deliberately one-way: harness adds the todo; claiming, updating
//! and completing it stay with LoopX's own lease protocol.
//!
//! Verified against loopx 2.3.0: `todo add` with `--validation-command` and
//! `--task-repository`, JSON output. The supported version matrix is
//! [`SUPPORTED`]; optional [`status_pull`] reads todo state without claiming.
use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::bail;
use crate::journal;
use crate::paths::{self, Project};
use crate::tasks::{self, Task};
use crate::util::{self, HarnessError, Result};

pub const PRIORITIES: [&str; 5] = ["P0", "P1", "P2", "P3", "P4"];

/// LoopX CLI versions this bridge was checked against (lowest first).
///
/// Newer patch lines are accepted when [`version_ok`] can parse a matching
/// major.minor; a major jump needs an explicit matrix edit and a re-verify.
pub const SUPPORTED: &[&str] = &["2.3.0"];

/// One `loopx` invocation may take this long before harness gives up on it.
const CALL_TIMEOUT: Duration = Duration::from_secs(90);

/// Where the `loopx` program is, or `` when it is not installed.
pub fn executable() -> String {
    which("loopx").map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn which(program: &str) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let runnable = |path: &std::path::Path| {
        std::fs::metadata(path)
            .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    };
    let search = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&search) {
        let dir = if dir.as_os_str().is_empty() {
            std::path::PathBuf::from(".")
        } else {
            dir
        };
        let candidate = dir.join(program);
        if runnable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// The first line of `loopx --version`, or `` when it cannot be asked.
pub fn version() -> String {
    let path = executable();
    if path.is_empty() {
        return String::new();
    }
    let captured = util::capture_raw(
        &[path, "--version".to_string()],
        Path::new("."),
        Duration::from_secs(20),
        &[],
    );
    let out = String::from_utf8_lossy(&captured.out);
    let trimmed = out.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed.lines().next().unwrap_or("").to_string()
}

/// Digits `major.minor.patch` from a `loopx --version` line, when present.
pub fn parse_version_line(line: &str) -> Option<(u32, u32, u32)> {
    let re = version_re();
    let caps = re.captures(line)?;
    Some((
        caps.get(1)?.as_str().parse().ok()?,
        caps.get(2)?.as_str().parse().ok()?,
        caps.get(3)?.as_str().parse().ok()?,
    ))
}

fn version_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(\d+)\.(\d+)\.(\d+)").expect("version regex"))
}

/// Whether the installed LoopX line is in [`SUPPORTED`] (same major.minor, patch ≥).
pub fn version_ok(line: &str) -> bool {
    let Some((major, minor, patch)) = parse_version_line(line) else {
        return false;
    };
    SUPPORTED.iter().any(|supported| {
        let Some((s_maj, s_min, s_pat)) = parse_version_line(supported) else {
            return false;
        };
        major == s_maj && minor == s_min && patch >= s_pat
    })
}

/// Read-only snapshot of a pushed LoopX todo (never claims or completes).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TodoStatus {
    pub goal: String,
    pub todo: String,
    /// Raw status string from LoopX when present.
    pub status: String,
    /// Whole JSON object LoopX returned, for hosts that need more fields.
    #[serde(default)]
    pub raw: Value,
}

/// Optional status pull: ask LoopX how a mirrored todo looks, without taking a lease.
///
/// Uses `todo --todo-id <id> show` when the CLI speaks it; a refusal from LoopX is
/// returned as an error and never changes the harness task.
pub fn status_pull(project: &Project, task: &Task) -> Result<TodoStatus> {
    let link = link_of(task).ok_or_else(|| {
        HarnessError::new("task has no LoopX link; push it first")
    })?;
    let bound = binding(project)?;
    if bound.goal_id.is_empty() {
        bail!("no LoopX goal is bound to this project: `harness loopx bind <goal-id>`");
    }
    let args = vec![
        "todo".to_string(),
        "--todo-id".to_string(),
        link.todo.clone(),
        "show".to_string(),
    ];
    let data = call(&bound, &args, CALL_TIMEOUT)?;
    let status = data
        .get("status")
        .and_then(Value::as_str)
        .or_else(|| data.get("state").and_then(Value::as_str))
        .unwrap_or("")
        .to_string();
    Ok(TodoStatus {
        goal: link.goal,
        todo: link.todo,
        status,
        raw: data,
    })
}

fn binding_file(project: &Project) -> std::path::PathBuf {
    paths::project_state_dir(&project.id()).join("loopx.json")
}

/// Which LoopX goal this engineer uses for this project (default when none).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Binding {
    pub goal_id: String,
    pub registry: String,
    pub runtime_root: String,
    /// ISO stamp of when the binding was made.
    pub bound: String,
    /// Keys a newer harness wrote that this one does not model.
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

/// The binding of one project, or the empty default.
pub fn binding(project: &Project) -> Result<Binding> {
    match util::read_json(&binding_file(project))? {
        Some(value) => Ok(serde_json::from_value(value).unwrap_or_default()),
        None => Ok(Binding::default()),
    }
}

/// Bind a LoopX goal to this project; the binding lives in the engineer home, never in the repository.
pub fn bind(project: &Project, goal_id: &str, registry: &str, runtime_root: &str) -> Result<Binding> {
    let goal_id = goal_id.trim();
    if goal_id.is_empty() {
        bail!("binding needs a LoopX goal id (see `loopx status`)");
    }
    let binding = Binding {
        goal_id: goal_id.to_string(),
        registry: registry.to_string(),
        runtime_root: runtime_root.to_string(),
        bound: util::iso(util::now()),
        rest: Map::new(),
    };
    let value =
        serde_json::to_value(&binding).map_err(|error| HarnessError::new(error.to_string()))?;
    util::write_json(&binding_file(project), &value, util::DEFAULT_MODE)?;
    journal::log("loopx.bind", Some(project), vec![("goal", Value::from(goal_id))]);
    Ok(binding)
}

/// Take the binding back.
pub fn unbind(project: &Project) {
    let _ = fs::remove_file(binding_file(project));
}

/// ``git:github.com/owner/repo`` — the credential-free identity LoopX uses for workspace isolation.
pub fn repository_identity(project: &Project) -> String {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    let (code, url, _) = util::git(project.root.as_path(), &["config", "--get", "remote.origin.url"]);
    if code != 0 || url.is_empty() {
        return String::new();
    }
    let pattern = PATTERN.get_or_init(|| {
        Regex::new(r"(?:@|://)(?:[^@/]*@)?([^:/]+)[:/](.+?)(?:\.git)?/?$").expect("origin pattern")
    });
    let Some(found) = pattern.captures(url.trim()) else {
        return String::new();
    };
    format!(
        "git:{}/{}",
        &found[1],
        found[2].trim_start_matches('/')
    )
}

/// `shlex.quote`: what the shell reads back as one word.
fn shell_quote(part: &str) -> String {
    static UNSAFE: OnceLock<Regex> = OnceLock::new();
    if part.is_empty() {
        return "''".to_string();
    }
    let unsafe_chars =
        UNSAFE.get_or_init(|| Regex::new("[^a-zA-Z0-9_@%+=:,./-]").expect("quote pattern"));
    if !unsafe_chars.is_match(part) {
        return part.to_string();
    }
    format!("'{}'", part.replace('\'', "'\"'\"'"))
}

/// The command that starts this harness, by absolute path — never the PATH entry, which moves with
/// the shell. The `integrations` module owns the general form; until it lands, this binary itself.
fn launcher() -> String {
    std::env::current_exe()
        .ok()
        .filter(|path| path.is_file())
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| "harness".to_string())
}

/// The command LoopX runs (without a shell) before it lets the todo complete.
pub fn validation_command(project: &Project, task: &Task) -> String {
    let program = launcher();
    [
        program,
        "-C".to_string(),
        project.root.to_string_lossy().into_owned(),
        "dod".to_string(),
        "check".to_string(),
        "--task".to_string(),
        task.id.clone(),
    ]
    .iter()
    .map(|part| shell_quote(part))
    .collect::<Vec<_>>()
    .join(" ")
}

/// One answer of the `loopx` CLI, as its JSON envelope.
fn call(bound: &Binding, args: &[String], timeout: Duration) -> Result<Value> {
    let path = executable();
    if path.is_empty() {
        bail!("loopx is not on PATH");
    }
    let mut argv = vec![path];
    if !bound.registry.is_empty() {
        argv.push("--registry".to_string());
        argv.push(bound.registry.clone());
    }
    if !bound.runtime_root.is_empty() {
        argv.push("--runtime-root".to_string());
        argv.push(bound.runtime_root.clone());
    }
    argv.push("--format".to_string());
    argv.push("json".to_string());
    argv.extend(args.iter().cloned());
    let captured = util::capture_raw(&argv, Path::new("."), timeout, &[]);
    // util::capture_raw reports a child that could not start (or ran out of time) as exit 127 with
    // its reason on stderr and nothing on stdout; the Python saw the same thing as an exception.
    if captured.code == 127 && captured.out.is_empty() && !captured.err.is_empty() {
        bail!(
            "loopx did not answer: {}",
            String::from_utf8_lossy(&captured.err).trim()
        );
    }
    let raw = String::from_utf8_lossy(&captured.out);
    let data: Value = serde_json::from_str(raw.trim()).unwrap_or(Value::Object(Map::new()));
    let ok = data.get("ok").and_then(Value::as_bool).unwrap_or(false);
    if captured.code != 0 || !ok {
        let mut reason = String::new();
        for key in ["error", "reason"] {
            if let Some(Value::String(text)) = data.get(key) {
                if !text.is_empty() {
                    reason = text.clone();
                    break;
                }
            }
        }
        if reason.is_empty() {
            reason = util::one_line(&String::from_utf8_lossy(&captured.err), 240);
        }
        bail!(
            "loopx refused: {}",
            if reason.is_empty() {
                format!("exit {}", captured.code)
            } else {
                reason
            }
        );
    }
    Ok(data)
}

/// The link a pushed task carries on its record.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopxLink {
    pub goal: String,
    pub todo: String,
    /// ISO stamp of when the todo was pushed.
    pub pushed: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

/// The LoopX link on a task's record, when it was pushed.
pub fn link_of(task: &Task) -> Option<LoopxLink> {
    let raw = task.rest.get("links")?.get("loopx")?;
    if !raw.is_object() {
        return None;
    }
    serde_json::from_value(raw.clone()).ok()
}

fn set_link(task: &mut Task, link: &LoopxLink) {
    let value =
        serde_json::to_value(link).expect("a link is always serializable");
    match task.rest.get_mut("links") {
        Some(links @ Value::Object(_)) => {
            if let Some(links) = links.as_object_mut() {
                links.insert("loopx".to_string(), value);
            }
        }
        _ => {
            task.rest.insert(
                "links".to_string(),
                Value::Object(
                    [("loopx".to_string(), value)]
                        .into_iter()
                        .collect::<Map<String, Value>>(),
                ),
            );
        }
    }
}

/// Add the task to the bound LoopX goal as an agent todo. Returns the link stored on the task.
///
/// A task is pushed once: an existing link wins over another call.
pub fn push(project: &Project, task: &mut Task, priority: &str) -> Result<LoopxLink> {
    let bound = binding(project)?;
    if bound.goal_id.is_empty() {
        bail!("no LoopX goal is bound to this project: `harness loopx bind <goal-id>`");
    }
    if let Some(existing) = link_of(task) {
        return Ok(existing);
    }
    let mut level = if priority.is_empty() {
        tasks::priority(task, None).to_string()
    } else {
        priority.to_string()
    };
    if !PRIORITIES.contains(&level.as_str()) {
        level = "P1".to_string();
    }
    let text = util::one_line(
        &format!(
            "{} — harness task {}; done when its Definition of Done passes (`harness done`)",
            task.title, task.id
        ),
        220,
    );
    let mut args = vec![
        "todo".to_string(),
        "--goal-id".to_string(),
        bound.goal_id.clone(),
        "--role".to_string(),
        "agent".to_string(),
        "--text".to_string(),
        text,
        "--priority".to_string(),
        level,
        "--validation-command".to_string(),
        validation_command(project, task),
    ];
    let identity = repository_identity(project);
    if !identity.is_empty() {
        args.push("--task-repository".to_string());
        args.push(identity);
    }
    args.push("add".to_string());
    let data = call(&bound, &args, CALL_TIMEOUT)?;
    let todo = match data.get("todo_id") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    };
    let link = LoopxLink {
        goal: bound.goal_id.clone(),
        todo,
        pushed: util::iso(util::now()),
        rest: Map::new(),
    };
    set_link(task, &link);
    tasks::save(task)?;
    journal::log(
        "loopx.push",
        Some(project),
        vec![
            ("task", Value::from(task.id.as_str())),
            ("goal", Value::from(link.goal.as_str())),
            ("todo", Value::from(link.todo.as_str())),
        ],
    );
    Ok(link)
}

/// What to do in LoopX once the harness task is closed.
pub fn reminder(task: &Task) -> String {
    let Some(link) = link_of(task) else {
        return String::new();
    };
    format!(
        "LoopX todo {} (goal {}) mirrors this task: complete it through LoopX under your lease — \
         its validation runs `harness dod check`.",
        link.todo, link.goal
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use crate::testutil::{self, Home};
    use crate::util::TempDir;
    use std::fs;

    /// A scratch machine and repository whose `loopx` is a stand-in on `PATH`.
    struct World {
        home: Home,
        _dir: TempDir,
        root: std::path::PathBuf,
        project: Project,
        log: std::path::PathBuf,
    }

    impl World {
        fn new(prefix: &str) -> Self {
            let mut home = Home::new(prefix);
            home.set_more("HARNESS_PROJECT", "");
            home.set_more("GIT_CONFIG_NOSYSTEM", "1");
            home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
            home.set_more("GIT_TERMINAL_PROMPT", "0");
            std::fs::create_dir_all(paths::home()).unwrap();
            let dir = TempDir::new(prefix).unwrap();
            let root = dir.path().join("repo");
            testutil::repository(&root);
            let bin = dir.path().join("bin");
            fs::create_dir_all(&bin).unwrap();
            let log = dir.path().join("loopx-calls.log");
            fs::write(
                bin.join("loopx"),
                format!(
                    "#!/bin/sh\nfor arg in \"$@\"; do printf '%s\\n' \"$arg\" >> '{log}'; done\nprintf '%s\\n' '---' >> '{log}'\nif [ \"$1\" = \"--version\" ]; then echo 'loopx 9.9.9-standin'; exit 0; fi\nreply=\"${{STANDIN_REPLY:-}}\"\nif [ -z \"$reply\" ]; then reply='{{\"ok\": true, \"todo_id\": \"todo_abc123\"}}'; fi\necho \"$reply\"\nexit \"${{STANDIN_EXIT:-0}}\"\n",
                    log = log.display()
                ),
            )
            .unwrap();
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(bin.join("loopx"), fs::Permissions::from_mode(0o755)).unwrap();
            }
            let mut path = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                .collect::<Vec<_>>();
            path.insert(0, bin.clone());
            home.set_more(
                "PATH",
                &std::env::join_paths(path)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            );
            let project = Project::new(&root);
            Self {
                home,
                _dir: dir,
                root,
                project,
                log,
            }
        }

        /// One call of the stand-in: its arguments, in order. `--version` calls are kept too.
        fn calls(&self) -> Vec<Vec<String>> {
            let text = fs::read_to_string(&self.log).unwrap_or_default();
            text.split("---\n")
                .filter(|call| !call.is_empty())
                .map(|call| {
                    call.lines()
                        .filter(|line| !line.is_empty())
                        .map(String::from)
                        .collect()
                })
                .collect()
        }

        /// The calls that did something (every one but a `--version` probe).
        fn real_calls(&self) -> Vec<Vec<String>> {
            self.calls()
                .into_iter()
                .filter(|call| call.first().map(|first| first != "--version") == Some(true))
                .collect()
        }

        fn option<'a>(call: &'a [String], name: &str) -> &'a str {
            let at = call
                .iter()
                .position(|arg| arg == name)
                .expect("the option was passed");
            &call[at + 1]
        }

        fn new_task(&self, title: &str, due: &str, dod: &[&str], important: bool, focus: bool) -> Task {
            crate::tasks::create(
                &self.root,
                None,
                title,
                "",
                due,
                None,
                important,
                dod,
                &[],
                &[],
                Some(focus),
            )
            .unwrap()
        }

        fn bind(&self, goal: &str) {
            bind(&self.project, goal, "", "").unwrap();
        }

        fn write_engineer(&self, text: &str) {
            fs::write(paths::engineer_config(), text).unwrap();
            config::forget();
        }
    }

    #[test]
    fn version_reads_the_first_line_of_the_stand_ins_answer() {
        let _world = World::new("loopx-version-");
        assert_eq!(version(), "loopx 9.9.9-standin");
        assert!(executable().ends_with("loopx"), "{}", executable());
    }

    #[test]
    fn a_bound_project_pushes_each_task_as_a_todo() {
        let world = World::new("loopx-push-");
        world.bind_full("goal-shop", "/r/registry.json", "/r/runtime");
        let mut task = world.new_task("Add retry", "2h", &["Retries proven"], true, true);
        assert!(link_of(&task).is_none(), "creating does not push by itself");
        let link = push(&world.project, &mut task, "").unwrap();
        assert_eq!(link.goal, "goal-shop");
        assert_eq!(link.todo, "todo_abc123");
        assert!(!link.pushed.is_empty());
        let calls = world.real_calls();
        assert_eq!(calls.len(), 1);
        let call = &calls[0];
        assert_eq!(
            &call[..6],
            &[
                "--registry".to_string(),
                "/r/registry.json".to_string(),
                "--runtime-root".to_string(),
                "/r/runtime".to_string(),
                "--format".to_string(),
                "json".to_string()
            ]
        );
        assert_eq!(call[6], "todo");
        assert_eq!(call.last().unwrap(), "add");
        assert_eq!(World::option(call, "--goal-id"), "goal-shop");
        assert_eq!(World::option(call, "--role"), "agent");
        // A two-hour deadline makes the task urgent and important: P0.
        assert_eq!(World::option(call, "--priority"), "P0");
        assert!(World::option(call, "--text").contains("Add retry"));
        // No origin remote, so no repository identity is claimed.
        assert!(!call.iter().any(|arg| arg == "--task-repository"));
        let stored = crate::tasks::load(&task.id).unwrap();
        let link = link_of(&stored).expect("the link is kept on the task record");
        assert_eq!(link.todo, "todo_abc123");
    }

    #[test]
    fn the_todo_can_only_complete_when_the_definition_of_done_passes() {
        let world = World::new("loopx-validation-");
        world.bind("goal-shop");
        let mut task = world.new_task("Add retry", "", &["Retries proven"], true, true);
        push(&world.project, &mut task, "").unwrap();
        let calls = world.real_calls();
        let command = World::option(calls.last().unwrap(), "--validation-command");
        // LoopX splits this and runs it argv-style, no shell: `<program> -C <root> dod check --task <id>`.
        assert!(
            command.ends_with(&format!(
                "-C {} dod check --task {}",
                world.root.display(),
                task.id
            )),
            "{}",
            command
        );
    }

    #[test]
    fn closing_reminds_the_agent_to_complete_the_todo_in_loopx() {
        let world = World::new("loopx-remind-");
        world.bind("goal-shop");
        let mut task = world.new_task("Add retry", "", &["x"], true, true);
        push(&world.project, &mut task, "").unwrap();
        let stored = crate::tasks::load(&task.id).unwrap();
        let line = reminder(&stored);
        assert!(line.contains("LoopX todo todo_abc123"), "{}", line);
        assert!(line.contains("under your lease"), "{}", line);
        assert_eq!(reminder(&world.new_task("Other", "", &[], true, true)), "");
    }

    #[test]
    fn priority_follows_the_task() {
        let world = World::new("loopx-priority-");
        world.bind("goal-shop");
        let mut task = world.new_task("Someday", "", &["x"], false, false);
        push(&world.project, &mut task, "").unwrap();
        let call = world.real_calls().pop().unwrap();
        assert_eq!(World::option(&call, "--priority"), "P3");
    }

    #[test]
    fn an_unknown_priority_falls_back_to_p1() {
        let world = World::new("loopx-p1-");
        world.bind("goal-shop");
        let mut task = world.new_task("Add retry", "", &["x"], true, true);
        push(&world.project, &mut task, "P9").unwrap();
        let call = world.real_calls().pop().unwrap();
        assert_eq!(World::option(&call, "--priority"), "P1");
    }

    #[test]
    fn the_repository_is_identified_without_credentials() {
        let world = World::new("loopx-identity-");
        testutil::git(
            &world.root,
            &[
                "git",
                "remote",
                "add",
                "origin",
                "https://user:token@github.com/acme/shop.git",
            ],
        );
        assert_eq!(
            repository_identity(&world.project),
            "git:github.com/acme/shop"
        );
        testutil::git(
            &world.root,
            &["git", "remote", "set-url", "origin", "git@github.com:acme/shop.git"],
        );
        assert_eq!(
            repository_identity(&world.project),
            "git:github.com/acme/shop"
        );
        testutil::git(&world.root, &["git", "remote", "set-url", "origin", "/not/a/remote/url"]);
        assert_eq!(repository_identity(&world.project), "");
    }

    #[test]
    fn a_task_is_pushed_once() {
        let world = World::new("loopx-once-");
        world.bind("goal-shop");
        let mut task = world.new_task("Add retry", "", &["x"], true, true);
        let first = push(&world.project, &mut task, "").unwrap();
        let before = world.real_calls().len();
        let second = push(&world.project, &mut task, "").unwrap();
        assert_eq!(first, second);
        assert_eq!(world.real_calls().len(), before, "the second push is the stored link");
    }

    #[test]
    fn mirroring_can_be_switched_off_and_done_by_hand() {
        let world = World::new("loopx-mirror-");
        world.write_engineer("[loopx]\nmirror = false\n");
        world.bind("goal-shop");
        let mut task = world.new_task("Add retry", "", &["x"], true, true);
        push(&world.project, &mut task, "").unwrap();
        assert_eq!(world.real_calls().len(), 1, "the hand push is the only one");
    }

    #[test]
    fn a_refusal_from_loopx_never_costs_the_task() {
        let mut world = World::new("loopx-refused-");
        world.bind("goal-shop");
        world
            .home
            .set_more("STANDIN_REPLY", "{\"ok\": false, \"error\": \"goal_not_found\"}");
        let mut task = world.new_task("Add retry", "", &["x"], true, true);
        let error = push(&world.project, &mut task, "").unwrap_err();
        assert_eq!(error.message, "loopx refused: goal_not_found");
        let stored = crate::tasks::load(&task.id).unwrap();
        assert_eq!(stored.title, "Add retry");
        assert!(link_of(&stored).is_none(), "no link was recorded for a refused push");
    }

    #[test]
    fn a_wordless_refusal_names_the_exit_code() {
        let mut world = World::new("loopx-wordless-");
        world.bind("goal-shop");
        world.home.set_more("STANDIN_REPLY", "{}");
        world.home.set_more("STANDIN_EXIT", "3");
        let mut task = world.new_task("Add retry", "", &["x"], true, true);
        let error = push(&world.project, &mut task, "").unwrap_err();
        assert_eq!(error.message, "loopx refused: exit 3");
    }

    #[test]
    fn an_unbound_project_does_not_call_loopx_at_all() {
        let world = World::new("loopx-unbound-");
        let mut task = world.new_task("Add retry", "", &["x"], true, true);
        let error = push(&world.project, &mut task, "").unwrap_err();
        assert!(
            error.message.contains("harness loopx bind"),
            "{}",
            error.message
        );
        assert_eq!(world.calls().len(), 0);
    }

    #[test]
    fn the_binding_belongs_to_the_engineer_not_the_repository() {
        let world = World::new("loopx-binding-");
        world.bind("goal-shop");
        let (code, status, _) = util::git(&world.root, &["status", "--porcelain"]);
        assert_eq!((code, status.trim().to_string()), (0, String::new()));
        let bound = binding(&world.project).unwrap();
        assert_eq!(bound.goal_id, "goal-shop");
        assert!(bound.bound.starts_with("2"), "{}", bound.bound);
        assert!(
            paths::project_state_dir(&world.project.id())
                .join("loopx.json")
                .is_file(),
            "the binding lives in the engineer home"
        );
        unbind(&world.project);
        assert_eq!(binding(&world.project).unwrap(), Binding::default());
    }

    #[test]
    fn a_binding_needs_a_goal_id() {
        let world = World::new("loopx-nogoal-");
        let error = bind(&world.project, "  ", "", "").unwrap_err();
        assert_eq!(
            error.message,
            "binding needs a LoopX goal id (see `loopx status`)"
        );
    }

    #[test]
    fn without_loopx_installed_nothing_can_be_called() {
        let mut world = World::new("loopx-absent-");
        world.home.set_more("PATH", "/usr/bin:/bin");
        assert_eq!(executable(), "");
        assert_eq!(version(), "");
        let bound = Binding {
            goal_id: "goal-shop".to_string(),
            ..Binding::default()
        };
        let error = call(&bound, &["todo".to_string(), "add".to_string()], CALL_TIMEOUT).unwrap_err();
        assert_eq!(error.message, "loopx is not on PATH");
    }

    #[test]
    fn version_matrix_accepts_supported_minor_line() {
        assert!(version_ok("loopx 2.3.0"));
        assert!(version_ok("loopx 2.3.9"));
        assert!(!version_ok("loopx 2.2.9"));
        assert!(!version_ok("loopx 9.9.9-standin"));
        assert!(!version_ok("not a version"));
        assert_eq!(SUPPORTED, &["2.3.0"]);
    }

    #[test]
    fn status_pull_reads_todo_state_without_claiming() {
        let mut world = World::new("loopx-status-");
        world.bind("goal-shop");
        let mut task = world.new_task("Add retry", "", &["x"], true, true);
        push(&world.project, &mut task, "").unwrap();
        world.home.set_more(
            "STANDIN_REPLY",
            "{\"ok\": true, \"status\": \"open\", \"todo_id\": \"todo_abc123\"}",
        );
        let status = status_pull(&world.project, &task).unwrap();
        assert_eq!(status.todo, "todo_abc123");
        assert_eq!(status.goal, "goal-shop");
        assert_eq!(status.status, "open");
        let args = world.real_calls().last().unwrap().clone();
        assert!(args.iter().any(|a| a == "show"), "{args:?}");
        assert!(args.iter().any(|a| a == "--todo-id"), "{args:?}");
    }

    impl World {
        fn bind_full(&self, goal: &str, registry: &str, runtime_root: &str) {
            bind(&self.project, goal, registry, runtime_root).unwrap();
        }
    }
}
