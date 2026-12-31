//! The compose bridge: a provider of verifiable environments (protocol version 1) for a laptop,
//! where an instance is a docker compose project. The laptop counterpart of the k8s lane bridge.
//!
//! An instance is a compose project, named as `docker compose ls --all` lists it. The task a project
//! serves is the label `harness.dev/task=<task id>` on its services' containers (a compose project
//! name is lower case, a task id is not, so the name cannot carry it). A service's repository is the
//! label `harness.dev/repo` (else the service's name), its commit the label `harness.dev/commit` (else
//! the tag of its image).
//!
//! Facts: `route.lane` = `<project>`, or `<project> (task <id>)` when a task owns it; `code.<repo>` =
//! the commit, or `not running (<status>)` for a service whose containers are not all running, never
//! the commit it ran last; `config.<service>.<VAR>` = the environment value the container runs with,
//! read only when the key is named exactly (an environment holds secrets; `config.*` reads none).
//! A service's version is each container's id and `State.StartedAt` (and its status when stopped):
//! recreating or restarting the thing changes it, and nothing else does.
//!
//! Docker has no compare-and-set, so the conditional part is the bridge's own, kept on the laptop's
//! disk, which is the system of record here: every write takes the project's lock (a directory made
//! with `mkdir`, which only one process can make), reads the versions from docker inside it, and only
//! then writes. Of two writers on this laptop one gets `conflict`. A `docker compose up` run by hand
//! between the read and the write is not seen: the laptop has one owner. Changes are made by writing
//! an override file (JSON, which is YAML) and running `docker compose up -d --no-deps <service>`; an
//! undo effect carries the project, service, field, the value before and the override entry before,
//! so any process can compensate it. Claims are a JSON file beside the override, written under the
//! same lock (a new file, then a rename), with a fencing token that only grows.
//!
//! State lives in `<dir>/.harness-compose/<project>/` (`override.yml`, `claims.json`, `lock`),
//! `<dir>` being `--project-dir`, else the compose project's own directory.
//!
//! [`Compose`] is what the bridge needs of docker: [`DockerCli`] runs `docker`; [`Snapshot`] reads and
//! writes a JSON file shaped like `docker compose ls` and `docker inspect`, for trying a spec and for
//! tests. A snapshot's `up` is instant; a real one is not.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Map, Value};

pub const PROJECT_LABEL: &str = "com.docker.compose.project";
pub const SERVICE_LABEL: &str = "com.docker.compose.service";
pub const TASK_LABEL: &str = "harness.dev/task";
pub const REPO_LABEL: &str = "harness.dev/repo";
pub const COMMIT_LABEL: &str = "harness.dev/commit";
/// The directory, under the state root, that holds each project's override, claims and lock.
pub const STATE_DIR: &str = ".harness-compose";
/// Who answers when only a person can help: a laptop has one.
pub const OWNER: &str = "the owner of this machine";
const UNDO_PREFIX: &str = "compose:";
/// A lock older than this was left by a process that was killed (harness kills at the deadline).
const STALE_LOCK_S: u64 = 120;

/// Where the bridge keeps its state.
#[derive(Debug, Clone, Default)]
pub struct Config {
    /// The directory `.harness-compose/` goes in; `None`: each compose project's own directory.
    pub state_root: Option<PathBuf>,
}

/// A compose project as `docker compose ls --all --format json` lists it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Project {
    pub name: String,
    pub status: String,
    pub config_files: Vec<String>,
}

/// What the bridge needs of docker.
pub trait Compose {
    /// Whether the daemon answers (`docker info`).
    fn info(&mut self) -> Result<(), String>;
    /// Every compose project, stopped ones too.
    fn projects(&mut self) -> Result<Vec<Project>, String>;
    /// The containers of a project, stopped ones too, each as `docker inspect` prints it.
    fn containers(&mut self, project: &str) -> Result<Vec<Value>, String>;
    /// The directory a project's state goes in when the configuration names none.
    fn home_of(&mut self, project: &Project) -> PathBuf;
    /// Bring `service` up with `override_file` added to the project's files, recreating it when its
    /// configuration changed (`docker compose up -d --no-deps <service>`).
    fn up(&mut self, project: &Project, override_file: &Path, service: &str) -> Result<(), String>;
}

/// The bridge's answer to one request, as a protocol v1 response.
pub fn serve(request: &Value, config: &Config, compose: &mut dyn Compose) -> Value {
    let version = request.get("v").and_then(Value::as_u64).unwrap_or(0);
    if version != 1 {
        return json!({"ok": false, "code": "unsupported", "error": format!("protocol {version}: the compose bridge speaks 1")});
    }
    let op = text(request, "op");
    let answer = match op.as_str() {
        "discover" => discover(compose),
        "identify" | "observe" => identify(request, compose),
        "health" => compose
            .info()
            .map(|()| json!({"ok": true}))
            .map_err(Failure::from),
        "prepare" => prepare(request, config, compose),
        "claim" => claim(request, config, compose),
        "unclaim" => unclaim(request, config, compose),
        "compensate" => compensate(request, config, compose),
        other => Err(Failure::new(
            "unsupported",
            format!("the compose bridge does not offer `{other}`"),
        )),
    };
    answer.unwrap_or_else(|failure| {
        let mut out = json!({"ok": false, "code": failure.code, "error": failure.error});
        if let Some(what) = failure.needs_human {
            out["needs_human"] = json!({"owner": OWNER, "what": what});
        }
        out
    })
}

/// Read a request line, answer it, for `harness testbed serve compose`.
pub fn serve_line(line: &str, config: &Config, compose: &mut dyn Compose) -> String {
    let response = match serde_json::from_str::<Value>(line.trim()) {
        Ok(request) => serve(&request, config, compose),
        Err(error) => {
            json!({"ok": false, "code": "invalid", "error": format!("not a protocol request: {error}")})
        }
    };
    response.to_string()
}

/// Why an operation failed, as the protocol's `code` and a sentence; `needs_human` says what only
/// the owner of the machine can give.
struct Failure {
    code: &'static str,
    error: String,
    needs_human: Option<String>,
}

impl Failure {
    fn new(code: &'static str, error: String) -> Self {
        Failure {
            code,
            error,
            needs_human: None,
        }
    }
}

impl From<String> for Failure {
    /// What docker said, as a code: a socket this user may not open is the owner's to fix, docker not
    /// installed too; anything else may succeed later.
    fn from(error: String) -> Self {
        let lower = error.to_lowercase();
        if lower.contains("permission denied")
            && (lower.contains("docker daemon socket") || lower.contains("docker.sock"))
        {
            return Failure {
                code: "needs_human",
                needs_human: Some("access to the Docker socket for this user (the docker group, or Docker Desktop running as them)".to_string()),
                error,
            };
        }
        if lower.contains("not installed") {
            return Failure {
                code: "needs_human",
                needs_human: Some("Docker installed, with the compose plugin".to_string()),
                error,
            };
        }
        Failure::new("unavailable", error)
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn at<'a>(value: &'a Value, path: &[&str]) -> &'a Value {
    path.iter()
        .fold(value, |value, key| value.get(*key).unwrap_or(&Value::Null))
}

fn label<'a>(container: &'a Value, key: &str) -> &'a str {
    at(container, &["Config", "Labels", key])
        .as_str()
        .unwrap_or_default()
}

fn discover(compose: &mut dyn Compose) -> Result<Value, Failure> {
    let mut names: Vec<String> = compose
        .projects()?
        .into_iter()
        .map(|project| project.name)
        .collect();
    names.sort();
    names.dedup();
    Ok(json!({"ok": true, "instances": names}))
}

/// The project a request means, with its containers: the one named by `instance`, else the one
/// whose containers carry the task's label. `None` when there is neither.
fn project_of(
    request: &Value,
    compose: &mut dyn Compose,
) -> Result<Option<(Project, Vec<Value>)>, Failure> {
    let instance = text(request, "instance");
    let task = text(request, "task");
    if instance.is_empty() && task.is_empty() {
        return Ok(None);
    }
    let projects = compose.projects()?;
    if !instance.is_empty() {
        let Some(project) = projects
            .into_iter()
            .find(|project| project.name == instance)
        else {
            return Err(Failure::new(
                "not_found",
                format!(
                    "no compose project {instance}: `docker compose ls --all` does not list it"
                ),
            ));
        };
        let containers = compose.containers(&project.name)?;
        return Ok(Some((project, containers)));
    }
    let mut found = Vec::new();
    for project in projects {
        let containers = compose.containers(&project.name)?;
        if containers
            .iter()
            .any(|container| label(container, TASK_LABEL) == task)
        {
            found.push((project, containers));
        }
    }
    match found.len() {
        0 => Ok(None),
        1 => Ok(found.pop()),
        _ => Err(Failure::new(
            "invalid",
            format!(
                "more than one compose project carries {TASK_LABEL}={task}: {}",
                found
                    .iter()
                    .map(|(project, _)| project.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )),
    }
}

/// One service of a project, as its containers run it.
struct Service {
    repo: String,
    commit: String,
    /// Where the commit is written: `label` or `image`.
    source: &'static str,
    /// `None` while every container runs; else what they are.
    stopped: Option<String>,
    /// Replicas that run another commit than the first.
    differ: Vec<String>,
    version: String,
    /// The first container by name: what a field is read from.
    first: Value,
}

fn container_version(container: &Value) -> String {
    let id = at(container, &["Id"]).as_str().unwrap_or_default();
    let short = &id[..id.len().min(12)];
    let started = at(container, &["State", "StartedAt"])
        .as_str()
        .unwrap_or_default();
    if at(container, &["State", "Running"]).as_bool() == Some(true) {
        format!("{short}@{started}")
    } else {
        format!(
            "{short}@{started}:{}",
            at(container, &["State", "Status"])
                .as_str()
                .unwrap_or("stopped")
        )
    }
}

fn commit_of(container: &Value) -> (String, &'static str) {
    match at(container, &["Config", "Labels", COMMIT_LABEL]).as_str() {
        Some(commit) => (commit.to_string(), "label"),
        None => (
            tag_of(
                at(container, &["Config", "Image"])
                    .as_str()
                    .unwrap_or_default(),
            )
            .unwrap_or_default(),
            "image",
        ),
    }
}

/// The services of a project, by service name.
fn services(containers: &[Value]) -> BTreeMap<String, Service> {
    let mut grouped: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for container in containers {
        let service = label(container, SERVICE_LABEL);
        if !service.is_empty() {
            grouped
                .entry(service.to_string())
                .or_default()
                .push(container);
        }
    }
    let mut out = BTreeMap::new();
    for (name, mut replicas) in grouped {
        replicas.sort_by_key(|container| {
            at(container, &["Name"])
                .as_str()
                .unwrap_or_default()
                .to_string()
        });
        let first = replicas[0];
        let repo = at(first, &["Config", "Labels", REPO_LABEL])
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| name.clone());
        let (commit, source) = commit_of(first);
        let not_running: Vec<String> = replicas
            .iter()
            .filter(|container| at(container, &["State", "Running"]).as_bool() != Some(true))
            .map(|container| {
                at(container, &["State", "Status"])
                    .as_str()
                    .unwrap_or("stopped")
                    .to_string()
            })
            .collect();
        let stopped = if not_running.is_empty() {
            None
        } else if not_running.len() == replicas.len() {
            Some(not_running[0].clone())
        } else {
            Some(format!(
                "{} of {} {}",
                not_running.len(),
                replicas.len(),
                not_running[0]
            ))
        };
        let mut differ: Vec<String> = replicas
            .iter()
            .map(|container| commit_of(container).0)
            .filter(|other| *other != commit)
            .collect();
        differ.sort();
        differ.dedup();
        let version = replicas
            .iter()
            .map(|container| container_version(container))
            .collect::<Vec<_>>()
            .join(",");
        out.insert(
            name,
            Service {
                repo,
                commit,
                source,
                stopped,
                differ,
                version,
                first: first.clone(),
            },
        );
    }
    out
}

/// The tag of an image reference: after the last `:` that comes after the last `/`. A digest has none.
fn tag_of(image: &str) -> Option<String> {
    if image.contains('@') {
        return None;
    }
    let last = image.rsplit('/').next().unwrap_or(image);
    last.rsplit_once(':').map(|(_, tag)| tag.to_string())
}

/// The image reference with its tag (or digest) replaced by `tag`.
fn with_tag(image: &str, tag: &str) -> String {
    let base = image.split('@').next().unwrap_or(image);
    let (dir, last) = base
        .rsplit_once('/')
        .map(|(dir, last)| (format!("{dir}/"), last))
        .unwrap_or((String::new(), base));
    let name = last.split(':').next().unwrap_or(last);
    format!("{dir}{name}:{tag}")
}

fn env_of(container: &Value, var: &str) -> Option<String> {
    at(container, &["Config", "Env"])
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .find_map(|pair| {
            pair.split_once('=')
                .filter(|(name, _)| *name == var)
                .map(|(_, value)| value.to_string())
        })
}

/// The value of one field of a service's first container: `image`, `label <name>` or `env <name>`.
fn field_now(service: &Service, field: &str, name: &str) -> Option<String> {
    match field {
        "image" => at(&service.first, &["Config", "Image"])
            .as_str()
            .map(str::to_string),
        "label" => at(&service.first, &["Config", "Labels", name])
            .as_str()
            .map(str::to_string),
        _ => env_of(&service.first, name),
    }
}

fn wanted(keys: &[String], key: &str) -> bool {
    keys.is_empty()
        || keys.iter().any(|asked| {
            asked == key
                || asked
                    .strip_suffix('*')
                    .is_some_and(|prefix| key.starts_with(prefix))
        })
}

/// A short, stable digest of `text` (FNV-1a), for versions made of many parts.
fn digest(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

/// `config.<service>.<VAR>`: the service and the variable (a variable name has no dot).
fn config_key(key: &str) -> Option<(&str, &str)> {
    key.strip_prefix("config.")?
        .rsplit_once('.')
        .filter(|(service, var)| !service.is_empty() && !var.is_empty())
}

/// The facts of one project, for `keys`.
fn facts_of(project: &Project, containers: &[Value], keys: &[String]) -> Map<String, Value> {
    let services = services(containers);
    let mut facts = Map::new();
    if wanted(keys, "route.lane") {
        let mut owners: Vec<&str> = containers
            .iter()
            .map(|container| label(container, TASK_LABEL))
            .filter(|task| !task.is_empty())
            .collect();
        owners.sort();
        owners.dedup();
        let value = if owners.is_empty() {
            project.name.clone()
        } else {
            format!("{} (task {})", project.name, owners.join(", "))
        };
        let versions: Vec<&str> = services
            .values()
            .map(|service| service.version.as_str())
            .collect();
        let version = digest(&format!("{}|{}", owners.join(","), versions.join("|")));
        facts.insert(
            "route.lane".to_string(),
            json!({"value": value, "version": version}),
        );
    }
    for service in services.values() {
        let key = format!("code.{}", service.repo);
        if !wanted(keys, &key) {
            continue;
        }
        let value = match &service.stopped {
            Some(status) => format!("not running ({status})"),
            None if service.commit.is_empty() => {
                format!("(no commit: label {COMMIT_LABEL} or tag the image)")
            }
            None if !service.differ.is_empty() => format!(
                "{} (replicas differ: {})",
                service.commit,
                service.differ.join(", ")
            ),
            None => service.commit.clone(),
        };
        facts.insert(key, json!({"value": value, "version": service.version}));
    }
    // An environment is read only by its exact key: `config.*` would put secrets into evidence.
    for key in keys {
        let Some((name, var)) = config_key(key) else {
            continue;
        };
        let Some(service) = services.get(name) else {
            continue;
        };
        let value = match &service.stopped {
            Some(status) => format!("not running ({status})"),
            None => env_of(&service.first, var).unwrap_or_else(|| "(unset)".to_string()),
        };
        facts.insert(
            key.clone(),
            json!({"value": value, "version": service.version}),
        );
    }
    facts
}

fn keys_of(request: &Value) -> Vec<String> {
    request
        .get("keys")
        .and_then(Value::as_array)
        .map(|keys| {
            keys.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn identify(request: &Value, compose: &mut dyn Compose) -> Result<Value, Failure> {
    let keys = keys_of(request);
    let mut instances = Vec::new();
    let facts = match project_of(request, compose)? {
        Some((project, containers)) => {
            instances.push(project.name.clone());
            facts_of(&project, &containers, &keys)
        }
        None => {
            let mut facts = Map::new();
            if wanted(&keys, "route.lane") {
                // Never the task id: `isolate = "task"` holds on a value that names it.
                facts.insert("route.lane".to_string(), json!({"value": format!("none (no compose project has {TASK_LABEL} of this task)")}));
            }
            facts
        }
    };
    let mut answer = json!({"ok": true, "facts": facts, "instances": instances});
    if text(request, "op") == "observe" {
        answer["satisfied"] = json!(true);
    }
    Ok(answer)
}

fn conflict(key: &str, now: &str) -> Value {
    json!({"ok": false, "code": "conflict", "conflict": {key: now}, "error": format!("{key} changed: it is at version {now} now; read it again")})
}

fn hex(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<String> {
    if text.len() % 2 != 0 {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

// --- State on the laptop's disk: the lock, the override, the claims. -------------------------------

fn state_dir(config: &Config, compose: &mut dyn Compose, project: &Project) -> PathBuf {
    let root = config
        .state_root
        .clone()
        .unwrap_or_else(|| compose.home_of(project));
    root.join(STATE_DIR).join(&project.name)
}

fn io(path: &Path, error: std::io::Error) -> Failure {
    Failure::new("internal", format!("{}: {error}", path.display()))
}

/// Run `work` holding the project's lock: a directory only one process can make. A lock older than
/// [`STALE_LOCK_S`] was left by a killed process and is broken.
fn locked<T>(dir: &Path, work: impl FnOnce() -> Result<T, Failure>) -> Result<T, Failure> {
    std::fs::create_dir_all(dir).map_err(|error| io(dir, error))?;
    let lock = dir.join("lock");
    let mut tries = 0;
    loop {
        match std::fs::create_dir(&lock) {
            Ok(()) => break,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let age = std::fs::metadata(&lock)
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|at| at.elapsed().ok());
                if age.is_some_and(|age| age.as_secs() > STALE_LOCK_S) {
                    let _ = std::fs::remove_dir(&lock);
                    continue;
                }
                if tries >= 1000 {
                    return Err(Failure::new(
                        "unavailable",
                        format!("{} is held by another write; try again", lock.display()),
                    ));
                }
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(error) => return Err(io(&lock, error)),
        }
    }
    let result = work();
    let _ = std::fs::remove_dir(&lock);
    result
}

fn read_json(path: &Path) -> Result<Value, Failure> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|error| Failure::new("internal", format!("{}: {error}", path.display()))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(error) => Err(io(path, error)),
    }
}

/// Write a file whole: a new file beside it, then a rename, so a reader sees the old or the new.
fn write_json(path: &Path, value: &Value) -> Result<(), Failure> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temporary = path.with_extension(format!("{}.{nanos}.new", std::process::id()));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .and_then(|mut file| {
            std::io::Write::write_all(
                &mut file,
                serde_json::to_string_pretty(value)
                    .unwrap_or_default()
                    .as_bytes(),
            )
        })
        .and_then(|()| std::fs::rename(&temporary, path));
    written.map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        io(path, error)
    })
}

/// Compose interpolates `$` in the files it reads; a value is written with `$$`.
fn escape(value: &str) -> String {
    value.replace('$', "$$")
}

fn unescape(value: &str) -> String {
    value.replace("$$", "$")
}

/// Where a field lives in the override: `services.<service>.image`, `.labels.<name>` or `.environment.<name>`.
fn override_path(service: &str, field: &str, name: &str) -> Vec<String> {
    match field {
        "image" => vec!["services".into(), service.into(), "image".into()],
        "label" => vec![
            "services".into(),
            service.into(),
            "labels".into(),
            name.into(),
        ],
        _ => vec![
            "services".into(),
            service.into(),
            "environment".into(),
            name.into(),
        ],
    }
}

fn override_get(document: &Value, path: &[String]) -> Option<String> {
    path.iter()
        .try_fold(document, |value, key| value.get(key.as_str()))?
        .as_str()
        .map(unescape)
}

/// Set (or, with `None`, remove) one entry of the override, making the maps on the way.
fn override_set(document: &mut Value, path: &[String], value: Option<&str>) {
    if !document.is_object() {
        *document = json!({});
    }
    let (last, parents) = path.split_last().expect("an override path has a key");
    let mut here = document;
    for key in parents {
        let map = here.as_object_mut().expect("an override holds maps");
        let next = map.entry(key.clone()).or_insert_with(|| json!({}));
        if !next.is_object() {
            *next = json!({});
        }
        here = next;
    }
    let map = here.as_object_mut().expect("an override holds maps");
    match value {
        Some(value) => {
            map.insert(last.clone(), Value::String(escape(value)));
        }
        None => {
            map.remove(last);
        }
    }
}

/// Write the override with one entry changed and bring the service up. If `up` fails, the override is
/// put back as it was: all of it, or none.
fn apply(
    compose: &mut dyn Compose,
    project: &Project,
    dir: &Path,
    service: &str,
    path: &[String],
    value: Option<&str>,
) -> Result<(), Failure> {
    let file = dir.join("override.yml");
    let before = read_json(&file)?;
    let mut after = before.clone();
    override_set(&mut after, path, value);
    write_json(&file, &after)?;
    if let Err(error) = compose.up(project, &file, service) {
        let _ = if before.as_object().is_some_and(|map| map.is_empty()) {
            std::fs::remove_file(&file).map_err(|e| io(&file, e))
        } else {
            write_json(&file, &before)
        };
        return Err(Failure::from(error));
    }
    Ok(())
}

fn prepare(request: &Value, config: &Config, compose: &mut dyn Compose) -> Result<Value, Failure> {
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    let Some((project, _)) = project_of(request, compose)? else {
        return Err(Failure::new(
            "not_found",
            format!(
                "no compose project: name an instance, or label a project's services {TASK_LABEL}"
            ),
        ));
    };
    let dir = state_dir(config, compose, &project);
    let expected: BTreeMap<String, String> = request
        .get("if_version")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .map(|(key, value)| (key.clone(), value.as_str().unwrap_or_default().to_string()))
                .collect()
        })
        .unwrap_or_default();
    let key = text(&params, "key");
    let value = text(&params, "value");
    let resource = text(&params, "resource");
    let token = text(request, "token");
    locked(&dir, || {
        // A write under a claim names its token: a token that is not the claim's now is refused.
        if !resource.is_empty() && !token.is_empty() {
            let held = claim_of(&read_json(&dir.join("claims.json"))?, &resource)
                .map(|(_, token)| token)
                .unwrap_or_default();
            if held != token {
                return Ok(
                    json!({"ok": false, "code": "conflict", "conflict": {format!("claim.{resource}"): held},
                    "error": format!("token {token} is not the claim on {resource} (it is {})", if held.is_empty() { "unclaimed" } else { &held })}),
                );
            }
        }
        // The versions now, read inside the lock: any that moved is a conflict before anything is written.
        let containers = compose.containers(&project.name)?;
        let mut asked: Vec<String> = expected.keys().cloned().collect();
        if !key.is_empty() {
            asked.push(key.clone());
        }
        let now = facts_of(&project, &containers, &asked);
        for (key, version) in &expected {
            let current = now
                .get(key)
                .and_then(|fact| fact.get("version"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if current != version {
                return Ok(conflict(key, current));
            }
        }
        if key.is_empty() {
            return Ok(json!({"ok": true}));
        }
        let services = services(&containers);
        let (name, field, var, new) = if let Some(repo) = key.strip_prefix("code.") {
            let Some((name, service)) = services.iter().find(|(_, service)| service.repo == repo)
            else {
                return Ok(
                    json!({"ok": false, "code": "refused", "error": format!("project {} does not run {repo}: adding a service is the compose file's job", project.name)}),
                );
            };
            match service.source {
                "label" => (
                    name.clone(),
                    "label",
                    COMMIT_LABEL.to_string(),
                    value.clone(),
                ),
                _ => {
                    let image = field_now(service, "image", "").unwrap_or_default();
                    (
                        name.clone(),
                        "image",
                        String::new(),
                        with_tag(&image, &value),
                    )
                }
            }
        } else if let Some((name, var)) = config_key(&key) {
            if !services.contains_key(name) {
                return Ok(
                    json!({"ok": false, "code": "not_found", "error": format!("project {} has no service {name}", project.name)}),
                );
            }
            (name.to_string(), "env", var.to_string(), value.clone())
        } else {
            return Ok(
                json!({"ok": false, "code": "unsupported", "error": format!("the compose bridge prepares code.<repo> and config.<service>.<VAR>, not {key}")}),
            );
        };
        let old = field_now(&services[&name], field, &var);
        let path = override_path(&name, field, &var);
        let was = override_get(&read_json(&dir.join("override.yml"))?, &path);
        apply(compose, &project, &dir, &name, &path, Some(&new))?;
        let undo = json!({"project": project.name, "service": name, "key": key, "field": field, "name": var, "old": old, "new": new, "was": was});
        let what = format!(
            "{key} in {} set to {value} (was {})",
            project.name,
            old.as_deref().unwrap_or("unset")
        );
        Ok(
            json!({"ok": true, "effects": [{"id": format!("{UNDO_PREFIX}{}", hex(&undo.to_string())), "what": what, "kind": "undo"}]}),
        )
    })
}

fn compensate(
    request: &Value,
    config: &Config,
    compose: &mut dyn Compose,
) -> Result<Value, Failure> {
    let token = text(request, "token");
    let Some(undo) = token
        .strip_prefix(UNDO_PREFIX)
        .and_then(unhex)
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return Ok(
            json!({"ok": false, "code": "not_found", "error": format!("{token} is not an effect of the compose bridge")}),
        );
    };
    let (project_name, name, key, field, var) = (
        text(&undo, "project"),
        text(&undo, "service"),
        text(&undo, "key"),
        text(&undo, "field"),
        text(&undo, "name"),
    );
    let old = undo.get("old").and_then(Value::as_str).map(str::to_string);
    let new = text(&undo, "new");
    let was = undo.get("was").and_then(Value::as_str).map(str::to_string);
    let Some(project) = compose
        .projects()?
        .into_iter()
        .find(|project| project.name == project_name)
    else {
        return Ok(
            json!({"ok": false, "code": "not_found", "error": format!("no compose project {project_name}: there is nothing to undo in it")}),
        );
    };
    let dir = state_dir(config, compose, &project);
    locked(&dir, || {
        let containers = compose.containers(&project.name)?;
        let services = services(&containers);
        let Some(service) = services.get(&name) else {
            return Ok(
                json!({"ok": false, "code": "not_found", "error": format!("project {project_name} has no service {name} now")}),
            );
        };
        let current = field_now(service, &field, &var);
        if current == old {
            // Undone already: a second compensate changes nothing and reports nothing.
            return Ok(json!({"ok": true}));
        }
        if current.as_deref() != Some(new.as_str()) {
            return Ok(
                json!({"ok": false, "code": "conflict", "conflict": {key.clone(): service.version},
                "error": format!("{key} in {project_name} is {} now, not {new}: someone changed it since; undoing would overwrite them",
                    current.as_deref().unwrap_or("unset"))}),
            );
        }
        apply(
            compose,
            &project,
            &dir,
            &name,
            &override_path(&name, &field, &var),
            was.as_deref(),
        )?;
        Ok(json!({"ok": true}))
    })
}

fn claim_of(claims: &Value, resource: &str) -> Option<(String, String)> {
    let held = at(claims, &["claims", resource]);
    Some((
        held.get("holder")?.as_str()?.to_string(),
        held.get("token")?.as_str()?.to_string(),
    ))
}

fn claims_place(
    request: &Value,
    config: &Config,
    compose: &mut dyn Compose,
) -> Result<PathBuf, Failure> {
    match project_of(request, compose)? {
        Some((project, _)) => Ok(state_dir(config, compose, &project)),
        None => Err(Failure::new(
            "invalid",
            "name an instance: claims are kept with a compose project".to_string(),
        )),
    }
}

fn claim(request: &Value, config: &Config, compose: &mut dyn Compose) -> Result<Value, Failure> {
    let resource = text(request.get("params").unwrap_or(&Value::Null), "resource");
    if resource.is_empty() {
        return Ok(
            json!({"ok": false, "code": "invalid", "error": "a claim names params.resource"}),
        );
    }
    let dir = claims_place(request, config, compose)?;
    let task = text(request, "task");
    let holder = if task.is_empty() {
        "unknown".to_string()
    } else {
        task
    };
    locked(&dir, || {
        let file = dir.join("claims.json");
        let mut claims = read_json(&file)?;
        if let Some((task, _)) = claim_of(&claims, &resource) {
            return Ok(
                json!({"ok": false, "code": "held", "error": format!("{resource} is claimed by {task}")}),
            );
        }
        let fence = at(&claims, &["fences", &resource]).as_u64().unwrap_or(0) + 1;
        if !claims.is_object() {
            claims = json!({});
        }
        for part in ["fences", "claims"] {
            if !claims[part].is_object() {
                claims[part] = json!({});
            }
        }
        claims["fences"][&resource] = json!(fence);
        claims["claims"][&resource] = json!({"holder": holder, "token": fence.to_string()});
        write_json(&file, &claims)?;
        Ok(
            json!({"ok": true, "claim": {"resource": resource, "token": fence.to_string(), "expires": ""}}),
        )
    })
}

fn unclaim(request: &Value, config: &Config, compose: &mut dyn Compose) -> Result<Value, Failure> {
    let resource = text(request.get("params").unwrap_or(&Value::Null), "resource");
    let token = text(request, "token");
    let dir = claims_place(request, config, compose)?;
    locked(&dir, || {
        let file = dir.join("claims.json");
        let mut claims = read_json(&file)?;
        let Some((_, held)) = claim_of(&claims, &resource) else {
            return Ok(json!({"ok": true}));
        };
        if held != token {
            return Ok(
                json!({"ok": false, "code": "conflict", "conflict": {format!("claim.{resource}"): held}, "error": format!("token {token} is not the claim on {resource} (it is {held})")}),
            );
        }
        if let Some(map) = claims.get_mut("claims").and_then(Value::as_object_mut) {
            map.remove(&resource);
        }
        write_json(&file, &claims)?;
        Ok(json!({"ok": true}))
    })
}

// --- docker itself. --------------------------------------------------------------------------------

/// Docker reached through its command line.
pub struct DockerCli {
    pub program: String,
}

impl DockerCli {
    fn run(&self, args: &[String]) -> Result<String, String> {
        let output = Command::new(&self.program)
            .args(args)
            .output()
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    format!("docker is not installed: cannot run {}", self.program)
                } else {
                    format!("cannot run {}: {error}", self.program)
                }
            })?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            let last = said
                .lines()
                .map(str::trim)
                .rfind(|line| !line.is_empty())
                .unwrap_or("no message");
            return Err(format!(
                "{} {}: {last}",
                self.program,
                args.first().map(String::as_str).unwrap_or_default()
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn json(&self, args: &[String]) -> Result<Value, String> {
        let out = self.run(args)?;
        serde_json::from_str(out.trim()).map_err(|error| {
            format!(
                "{} {} printed no JSON: {error}",
                self.program,
                args.join(" ")
            )
        })
    }
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| arg.to_string()).collect()
}

impl Compose for DockerCli {
    fn info(&mut self) -> Result<(), String> {
        let info = self.json(&strings(&["info", "--format", "{{json .}}"]))?;
        // A client that reaches no daemon still prints its half, with the server's errors.
        match info.get("ServerErrors").and_then(Value::as_array) {
            Some(errors) if !errors.is_empty() => Err(errors
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("; ")),
            _ => Ok(()),
        }
    }

    fn projects(&mut self) -> Result<Vec<Project>, String> {
        let listed = self.json(&strings(&["compose", "ls", "--all", "--format", "json"]))?;
        Ok(projects_of(&listed))
    }

    fn containers(&mut self, project: &str) -> Result<Vec<Value>, String> {
        let filter = format!("label={PROJECT_LABEL}={project}");
        let ids = self.run(&strings(&[
            "ps",
            "-a",
            "-q",
            "--no-trunc",
            "--filter",
            &filter,
        ]))?;
        let ids: Vec<String> = ids.split_whitespace().map(str::to_string).collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut args = vec!["inspect".to_string()];
        args.extend(ids);
        Ok(self.json(&args)?.as_array().cloned().unwrap_or_default())
    }

    fn home_of(&mut self, project: &Project) -> PathBuf {
        project
            .config_files
            .first()
            .and_then(|file| Path::new(file).parent())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn up(&mut self, project: &Project, override_file: &Path, service: &str) -> Result<(), String> {
        let mut args = strings(&["compose", "-p", &project.name]);
        for file in &project.config_files {
            args.extend(["-f".to_string(), file.clone()]);
        }
        args.extend(["-f".to_string(), override_file.display().to_string()]);
        args.extend(strings(&["up", "-d", "--no-deps", service]));
        self.run(&args).map(|_| ())
    }
}

/// Projects from `docker compose ls --format json`: `[{Name, Status, ConfigFiles}]`, the files
/// comma separated.
fn projects_of(listed: &Value) -> Vec<Project> {
    listed
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|project| Project {
            name: text(project, "Name"),
            status: text(project, "Status"),
            config_files: text(project, "ConfigFiles")
                .split(',')
                .map(str::trim)
                .filter(|file| !file.is_empty())
                .map(str::to_string)
                .collect(),
        })
        .filter(|project| !project.name.is_empty())
        .collect()
}

/// Docker kept in a JSON file: `{"revision": n, "daemon": "running", "projects": [...], "containers":
/// [...]}`, the projects shaped like `docker compose ls --format json` and the containers like `docker
/// inspect`. `daemon` may be `stopped` or `denied`, and every call then fails as docker does. `up`
/// is applied under a lock file and is instant: each container keeps the configuration it was first
/// seen with (`HarnessBase`), and runs that with the override on top; one whose configuration changed
/// is recreated with a new id and start time.
pub struct Snapshot {
    pub path: PathBuf,
}

/// The snapshot at `path`, for a caller that names a file.
pub fn snapshot(path: &Path) -> Snapshot {
    Snapshot {
        path: path.to_path_buf(),
    }
}

impl Snapshot {
    fn read(&self) -> Result<Value, String> {
        let text = std::fs::read_to_string(&self.path)
            .map_err(|error| format!("{}: {error}", self.path.display()))?;
        let world: Value = serde_json::from_str(&text).map_err(|error| {
            format!("{} is not a docker snapshot: {error}", self.path.display())
        })?;
        match text_or(&world, "daemon", "running").as_str() {
            "stopped" => Err("Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?".to_string()),
            "denied" => Err("permission denied while trying to connect to the Docker daemon socket at unix:///var/run/docker.sock".to_string()),
            _ => Ok(world),
        }
    }

    fn locked<T>(&self, work: impl FnOnce(&Self) -> Result<T, String>) -> Result<T, String> {
        let lock = self.path.with_extension("json.lock");
        let mut tries = 0;
        loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&lock)
            {
                Ok(_) => break,
                Err(_) if tries < 500 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(error) => return Err(format!("{}: {error}", lock.display())),
            }
        }
        let result = work(self);
        let _ = std::fs::remove_file(&lock);
        result
    }

    fn write(&self, world: &Value) -> Result<(), String> {
        let temporary = self.path.with_extension("json.new");
        std::fs::write(
            &temporary,
            serde_json::to_string_pretty(world).unwrap_or_default(),
        )
        .and_then(|()| std::fs::rename(&temporary, &self.path))
        .map_err(|error| format!("{}: {error}", self.path.display()))
    }
}

fn text_or(value: &Value, key: &str, default: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or(default)
        .to_string()
}

fn string_map(value: &Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

impl Compose for Snapshot {
    fn info(&mut self) -> Result<(), String> {
        self.read().map(|_| ())
    }

    fn projects(&mut self) -> Result<Vec<Project>, String> {
        Ok(projects_of(&self.read()?["projects"]))
    }

    fn containers(&mut self, project: &str) -> Result<Vec<Value>, String> {
        let world = self.read()?;
        Ok(world["containers"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|container| label(container, PROJECT_LABEL) == project)
            .collect())
    }

    fn home_of(&mut self, _project: &Project) -> PathBuf {
        self.path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn up(&mut self, project: &Project, override_file: &Path, service: &str) -> Result<(), String> {
        let overrides: Value = match std::fs::read_to_string(override_file) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|error| format!("{}: {error}", override_file.display()))?,
            Err(_) => json!({}),
        };
        let mine = at(&overrides, &["services", service]).clone();
        self.locked(|snapshot| {
            let mut world = snapshot.read()?;
            let mut revision = world["revision"].as_u64().unwrap_or(0);
            let containers = world.get_mut("containers").and_then(Value::as_array_mut).ok_or("no containers in the snapshot")?;
            let mut found = false;
            for container in containers.iter_mut() {
                if label(container, PROJECT_LABEL) != project.name || label(container, SERVICE_LABEL) != service {
                    continue;
                }
                found = true;
                if container.get("HarnessBase").is_none() {
                    container["HarnessBase"] = json!({"Image": container["Config"]["Image"], "Env": container["Config"]["Env"], "Labels": container["Config"]["Labels"]});
                }
                let base = container["HarnessBase"].clone();
                let image = mine.get("image").and_then(Value::as_str).map(unescape).map(Value::String).unwrap_or_else(|| base["Image"].clone());
                let mut env: Vec<Value> = Vec::new();
                let set = string_map(&mine["environment"]);
                for pair in base["Env"].as_array().cloned().unwrap_or_default() {
                    let name = pair.as_str().unwrap_or_default().split('=').next().unwrap_or_default().to_string();
                    if !set.contains_key(&name) {
                        env.push(pair);
                    }
                }
                for (name, value) in &set {
                    env.push(json!(format!("{name}={}", unescape(value.as_str().unwrap_or_default()))));
                }
                let mut labels = string_map(&base["Labels"]);
                for (name, value) in string_map(&mine["labels"]) {
                    labels.insert(name, json!(unescape(value.as_str().unwrap_or_default())));
                }
                let config = json!({"Image": image, "Env": env, "Labels": labels});
                let running = at(container, &["State", "Running"]).as_bool() == Some(true);
                let same = container["Config"]["Image"] == config["Image"] && container["Config"]["Env"] == config["Env"] && container["Config"]["Labels"] == config["Labels"];
                if same && running {
                    continue;
                }
                revision += 1;
                let name = at(container, &["Name"]).as_str().unwrap_or_default().to_string();
                let seed = digest(&format!("{name}#{revision}"));
                container["Id"] = json!(format!("{seed}{seed}{seed}{seed}"));
                container["Config"]["Image"] = config["Image"].clone();
                container["Config"]["Env"] = config["Env"].clone();
                container["Config"]["Labels"] = config["Labels"].clone();
                container["State"] = json!({"Status": "running", "Running": true, "StartedAt": format!("2026-01-01T00:00:00.{revision:09}Z")});
            }
            if !found {
                return Err(format!("no such service: {service}"));
            }
            world["revision"] = json!(revision);
            snapshot.write(&world)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(project: &str, service: &str, image: &str, id: &str, extra: Value) -> Value {
        let mut labels = json!({PROJECT_LABEL: project, SERVICE_LABEL: service});
        for (key, value) in string_map(&extra) {
            labels[key] = value;
        }
        json!({"Id": id, "Name": format!("/{project}-{service}-1"),
               "Config": {"Image": image, "Env": ["PATH=/bin", "RANKING=relevance"], "Labels": labels},
               "State": {"Status": "running", "Running": true, "StartedAt": "2026-12-01T10:00:00Z"}})
    }

    fn world(tag: &str) -> (PathBuf, Snapshot, Config) {
        let dir = std::env::temp_dir().join(format!("compose-bridge-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("docker.json");
        let mut stopped = container(
            "t42",
            "booking",
            "reg/booking:base222",
            "b0b0b0b0b0b0aaaa",
            json!({TASK_LABEL: "T-1"}),
        );
        stopped["State"] =
            json!({"Status": "exited", "Running": false, "StartedAt": "2026-12-01T09:00:00Z"});
        let docker = json!({
            "revision": 100,
            "daemon": "running",
            "projects": [
                {"Name": "t42", "Status": "running(1), exited(1)", "ConfigFiles": "/work/t42/compose.yml"},
                {"Name": "t43", "Status": "running(1)", "ConfigFiles": "/work/t43/compose.yml,/work/t43/compose.dev.yml"}
            ],
            "containers": [
                container("t42", "search", "reg:5000/search:abc1234", "a1a1a1a1a1a1ffff", json!({TASK_LABEL: "T-1"})),
                stopped,
                container("t43", "search", "reg:5000/search:def5678", "c3c3c3c3c3c3eeee", json!({REPO_LABEL: "search", COMMIT_LABEL: "def5678"})),
            ]
        });
        std::fs::write(&path, docker.to_string()).unwrap();
        (dir, Snapshot { path }, Config::default())
    }

    fn ask(docker: &mut Snapshot, config: &Config, mut request: Value) -> Value {
        if request.get("v").is_none() {
            request["v"] = json!(1);
        }
        serve(&request, config, docker)
    }

    fn edit(docker: &Snapshot, change: impl FnOnce(&mut Value)) {
        let mut world: Value =
            serde_json::from_str(&std::fs::read_to_string(&docker.path).unwrap()).unwrap();
        change(&mut world);
        std::fs::write(&docker.path, world.to_string()).unwrap();
    }

    #[test]
    fn another_protocol_version_or_an_unknown_operation_is_unsupported() {
        let (_dir, mut docker, config) = world("version");
        let later = ask(&mut docker, &config, json!({"v": 2, "op": "identify"}));
        assert_eq!(
            (later["ok"].clone(), later["code"].clone()),
            (json!(false), json!("unsupported"))
        );
        let none = ask(&mut docker, &config, json!({"v": 0, "op": "identify"}));
        assert_eq!(none["code"], "unsupported");
        let unknown = ask(&mut docker, &config, json!({"op": "frobnicate"}));
        assert_eq!(unknown["code"], "unsupported");
        assert_eq!(
            ask(&mut docker, &config, json!({"op": "act"}))["code"],
            "unsupported"
        );
        let grown = ask(
            &mut docker,
            &config,
            json!({"op": "discover", "x_future": {"a": 1}}),
        );
        assert_eq!(grown["ok"], true, "a field it does not know is ignored");
    }

    #[test]
    fn projects_are_discovered_and_a_daemon_that_does_not_answer_is_told_apart_from_one_this_user_may_not_reach(
    ) {
        let (_dir, mut docker, config) = world("discover");
        assert_eq!(
            ask(&mut docker, &config, json!({"op": "discover"}))["instances"],
            json!(["t42", "t43"])
        );
        assert_eq!(
            ask(&mut docker, &config, json!({"op": "health"})),
            json!({"ok": true})
        );
        let unknown = ask(
            &mut docker,
            &config,
            json!({"op": "identify", "instance": "t99"}),
        );
        assert_eq!(unknown["code"], "not_found");
        edit(&docker, |world| world["daemon"] = json!("stopped"));
        let down = ask(&mut docker, &config, json!({"op": "health"}));
        assert_eq!(down["code"], "unavailable", "{down}");
        assert_eq!(
            ask(&mut docker, &config, json!({"op": "discover"}))["code"],
            "unavailable"
        );
        edit(&docker, |world| world["daemon"] = json!("denied"));
        let denied = ask(&mut docker, &config, json!({"op": "health"}));
        assert_eq!(denied["code"], "needs_human", "{denied}");
        assert_eq!(denied["needs_human"]["owner"], OWNER);
        assert!(
            denied["needs_human"]["what"]
                .as_str()
                .unwrap()
                .contains("Docker socket"),
            "{denied}"
        );
    }

    #[test]
    fn a_task_s_project_is_found_by_its_label_and_a_stopped_service_reads_as_not_running() {
        let (_dir, mut docker, config) = world("identify");
        let found = ask(
            &mut docker,
            &config,
            json!({"op": "identify", "task": "T-1"}),
        );
        assert_eq!(found["ok"], true, "{found}");
        assert_eq!(found["instances"], json!(["t42"]));
        assert_eq!(found["facts"]["route.lane"]["value"], "t42 (task T-1)");
        assert_eq!(found["facts"]["code.search"]["value"], "abc1234");
        assert_eq!(
            found["facts"]["code.search"]["version"],
            "a1a1a1a1a1a1@2026-12-01T10:00:00Z"
        );
        // Not the commit it ran last: a stopped service runs nothing.
        assert_eq!(
            found["facts"]["code.booking"]["value"],
            "not running (exited)"
        );
        assert!(
            found["facts"]["code.booking"]["version"]
                .as_str()
                .unwrap()
                .ends_with(":exited"),
            "{found}"
        );
        // The environment is never read whole: it holds secrets.
        assert!(
            found["facts"]
                .as_object()
                .unwrap()
                .keys()
                .all(|key| !key.starts_with("config.")),
            "{found}"
        );
        let all = ask(
            &mut docker,
            &config,
            json!({"op": "identify", "task": "T-1", "keys": ["config.*"]}),
        );
        assert!(all["facts"].as_object().unwrap().is_empty(), "{all}");
        let named = ask(
            &mut docker,
            &config,
            json!({"op": "identify", "instance": "t42", "keys": ["config.search.RANKING", "config.search.NONE", "config.booking.RANKING"]}),
        );
        assert_eq!(
            named["facts"]["config.search.RANKING"]["value"],
            "relevance"
        );
        assert_eq!(named["facts"]["config.search.NONE"]["value"], "(unset)");
        assert_eq!(
            named["facts"]["config.booking.RANKING"]["value"],
            "not running (exited)"
        );
        let labelled = ask(
            &mut docker,
            &config,
            json!({"op": "identify", "instance": "t43", "keys": ["code.*"]}),
        );
        assert_eq!(labelled["facts"]["code.search"]["value"], "def5678");
        assert!(labelled["facts"].get("route.lane").is_none(), "{labelled}");
        let none = ask(
            &mut docker,
            &config,
            json!({"op": "identify", "task": "T-9"}),
        );
        let value = none["facts"]["route.lane"]["value"].as_str().unwrap();
        assert!(
            value.starts_with("none") && !value.contains("T-9"),
            "{none}"
        );
    }

    #[test]
    fn a_write_at_a_version_that_moved_is_a_conflict_and_changes_nothing() {
        let (dir, mut docker, config) = world("conflict");
        let read = ask(
            &mut docker,
            &config,
            json!({"op": "identify", "instance": "t42", "keys": ["config.search.RANKING"]}),
        );
        let version = read["facts"]["config.search.RANKING"]["version"]
            .as_str()
            .unwrap()
            .to_string();
        // Someone recreates the container between the read and the write.
        edit(&docker, |world| {
            world["containers"][0]["Id"] = json!("d4d4d4d4d4d4ffff")
        });
        let stale = ask(
            &mut docker,
            &config,
            json!({"op": "prepare", "instance": "t42",
            "if_version": {"config.search.RANKING": version}, "params": {"key": "config.search.RANKING", "value": "price"}}),
        );
        assert_eq!(stale["ok"], false, "{stale}");
        assert_eq!(stale["code"], "conflict");
        assert_eq!(
            stale["conflict"]["config.search.RANKING"],
            "d4d4d4d4d4d4@2026-12-01T10:00:00Z"
        );
        let after = ask(
            &mut docker,
            &config,
            json!({"op": "identify", "instance": "t42", "keys": ["config.search.RANKING"]}),
        );
        assert_eq!(
            after["facts"]["config.search.RANKING"]["value"],
            "relevance"
        );
        assert!(
            !dir.join(STATE_DIR).join("t42/override.yml").exists(),
            "nothing was written"
        );
        assert!(
            !dir.join(STATE_DIR).join("t42/lock").exists(),
            "the lock is given back"
        );
    }

    #[test]
    fn a_prepared_value_is_read_back_and_compensated_once() {
        let (dir, mut docker, config) = world("prepare");
        let read = ask(
            &mut docker,
            &config,
            json!({"op": "identify", "instance": "t42", "keys": ["config.search.RANKING"]}),
        );
        let version = read["facts"]["config.search.RANKING"]["version"].clone();
        let prepared = ask(
            &mut docker,
            &config,
            json!({"op": "prepare", "instance": "t42",
            "if_version": {"config.search.RANKING": version}, "params": {"key": "config.search.RANKING", "value": "pri$ce"}}),
        );
        assert_eq!(prepared["ok"], true, "{prepared}");
        let effect = prepared["effects"][0].clone();
        assert_eq!(effect["kind"], "undo");
        let written =
            std::fs::read_to_string(dir.join(STATE_DIR).join("t42/override.yml")).unwrap();
        assert!(
            written.contains("pri$$ce"),
            "compose interpolates $: {written}"
        );
        let now = ask(
            &mut docker,
            &config,
            json!({"op": "identify", "instance": "t42", "keys": ["config.search.RANKING", "code.search"]}),
        );
        assert_eq!(now["facts"]["config.search.RANKING"]["value"], "pri$ce");
        assert_ne!(
            now["facts"]["config.search.RANKING"]["version"], version,
            "recreated: a new version"
        );
        assert_eq!(now["facts"]["code.search"]["value"], "abc1234");
        // From another process: the id alone is enough.
        let mut other = snapshot(&docker.path);
        assert_eq!(
            serve(
                &json!({"v": 1, "op": "compensate", "token": effect["id"]}),
                &config,
                &mut other
            ),
            json!({"ok": true})
        );
        let back = ask(
            &mut docker,
            &config,
            json!({"op": "identify", "instance": "t42", "keys": ["config.search.RANKING"]}),
        );
        assert_eq!(back["facts"]["config.search.RANKING"]["value"], "relevance");
        let again = ask(
            &mut docker,
            &config,
            json!({"op": "compensate", "token": effect["id"]}),
        );
        assert_eq!(
            again,
            json!({"ok": true}),
            "a second compensate changes nothing and reports nothing"
        );
        let after_again = ask(
            &mut docker,
            &config,
            json!({"op": "identify", "instance": "t42", "keys": ["config.search.RANKING"]}),
        );
        assert_eq!(
            after_again["facts"]["config.search.RANKING"]["version"],
            back["facts"]["config.search.RANKING"]["version"]
        );

        // A commit carried by the image tag: the tag is replaced, and put back.
        let deployed = ask(
            &mut docker,
            &config,
            json!({"op": "prepare", "instance": "t42", "params": {"key": "code.search", "value": "fff0000"}}),
        );
        assert_eq!(deployed["ok"], true, "{deployed}");
        let read = ask(
            &mut docker,
            &config,
            json!({"op": "identify", "instance": "t42", "keys": ["code.search"]}),
        );
        assert_eq!(read["facts"]["code.search"]["value"], "fff0000");
        assert_eq!(
            ask(
                &mut docker,
                &config,
                json!({"op": "compensate", "token": deployed["effects"][0]["id"]})
            ),
            json!({"ok": true})
        );
        let read = ask(
            &mut docker,
            &config,
            json!({"op": "identify", "instance": "t42", "keys": ["code.search"]}),
        );
        assert_eq!(read["facts"]["code.search"]["value"], "abc1234");
        // One carried by the label: the label is written.
        let labelled = ask(
            &mut docker,
            &config,
            json!({"op": "prepare", "instance": "t43", "params": {"key": "code.search", "value": "0123456"}}),
        );
        assert_eq!(labelled["ok"], true, "{labelled}");
        let read = ask(
            &mut docker,
            &config,
            json!({"op": "identify", "instance": "t43", "keys": ["code.search"]}),
        );
        assert_eq!(read["facts"]["code.search"]["value"], "0123456");
        let unknown = ask(
            &mut docker,
            &config,
            json!({"op": "compensate", "token": "compose:zz"}),
        );
        assert_eq!(unknown["code"], "not_found");
    }

    #[test]
    fn an_undo_over_someone_else_s_change_is_refused() {
        let (_dir, mut docker, config) = world("undo-over");
        let mine = ask(
            &mut docker,
            &config,
            json!({"op": "prepare", "instance": "t42", "params": {"key": "config.search.RANKING", "value": "price"}}),
        );
        let theirs = ask(
            &mut docker,
            &config,
            json!({"op": "prepare", "instance": "t42", "params": {"key": "config.search.RANKING", "value": "distance"}}),
        );
        assert_eq!(theirs["ok"], true, "{theirs}");
        let undone = ask(
            &mut docker,
            &config,
            json!({"op": "compensate", "token": mine["effects"][0]["id"]}),
        );
        assert_eq!(undone["ok"], false);
        assert_eq!(undone["code"], "conflict");
        assert!(
            undone["conflict"]["config.search.RANKING"].is_string(),
            "{undone}"
        );
        assert!(
            undone["error"]
                .as_str()
                .unwrap()
                .contains("someone changed it since"),
            "{undone}"
        );
        let read = ask(
            &mut docker,
            &config,
            json!({"op": "identify", "instance": "t42", "keys": ["config.search.RANKING"]}),
        );
        assert_eq!(
            read["facts"]["config.search.RANKING"]["value"], "distance",
            "their change stands"
        );
    }

    #[test]
    fn one_claim_of_a_resource_wins_its_token_grows_and_a_stale_token_is_refused() {
        let (_dir, mut docker, config) = world("claim");
        let first = ask(
            &mut docker,
            &config,
            json!({"op": "claim", "instance": "t43", "task": "T-2", "params": {"resource": "device-1"}}),
        );
        assert_eq!(first["claim"]["token"], "1", "{first}");
        let second = ask(
            &mut docker,
            &config,
            json!({"op": "claim", "instance": "t43", "task": "T-3", "params": {"resource": "device-1"}}),
        );
        assert_eq!(second["code"], "held");
        assert!(
            second["error"].as_str().unwrap().contains("claimed by T-2"),
            "{second}"
        );
        let fenced = ask(
            &mut docker,
            &config,
            json!({"op": "prepare", "instance": "t43", "token": "0", "params": {"resource": "device-1"}}),
        );
        assert_eq!(fenced["code"], "conflict", "{fenced}");
        let under = ask(
            &mut docker,
            &config,
            json!({"op": "prepare", "instance": "t43", "token": "1", "params": {"resource": "device-1"}}),
        );
        assert_eq!(under, json!({"ok": true}));
        let wrong = ask(
            &mut docker,
            &config,
            json!({"op": "unclaim", "instance": "t43", "token": "7", "params": {"resource": "device-1"}}),
        );
        assert_eq!(wrong["code"], "conflict");
        assert_eq!(
            ask(
                &mut docker,
                &config,
                json!({"op": "unclaim", "instance": "t43", "token": "1", "params": {"resource": "device-1"}})
            ),
            json!({"ok": true})
        );
        let again = ask(
            &mut docker,
            &config,
            json!({"op": "claim", "instance": "t43", "params": {"resource": "device-1"}}),
        );
        assert_eq!(
            again["claim"]["token"], "2",
            "a fencing token never goes back"
        );
        let nowhere = ask(
            &mut docker,
            &config,
            json!({"op": "claim", "params": {"resource": "device-1"}}),
        );
        assert_eq!(nowhere["code"], "invalid");
    }

    #[test]
    fn of_many_sessions_claiming_at_once_exactly_one_wins() {
        let (_dir, docker, config) = world("race");
        let path = docker.path.clone();
        let handles: Vec<_> = (0..8)
            .map(|n| {
                let (path, config) = (path.clone(), config.clone());
                std::thread::spawn(move || {
                    let mut mine = snapshot(&path);
                    serve(&json!({"v": 1, "op": "claim", "instance": "t42", "task": format!("T-{n}"), "params": {"resource": "seat"}}), &config, &mut mine)
                })
            })
            .collect();
        let answers: Vec<Value> = handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect();
        assert_eq!(
            answers.iter().filter(|answer| answer["ok"] == true).count(),
            1,
            "{answers:?}"
        );
        assert!(
            answers
                .iter()
                .filter(|answer| answer["ok"] == false)
                .all(|answer| answer["code"] == "held"),
            "{answers:?}"
        );
    }

    #[test]
    fn state_goes_where_it_is_told_and_an_image_tag_is_read_and_replaced_after_the_registry_port() {
        let (dir, mut docker, _) = world("state");
        let elsewhere = dir.join("elsewhere");
        let config = Config {
            state_root: Some(elsewhere.clone()),
        };
        let claimed = ask(
            &mut docker,
            &config,
            json!({"op": "claim", "instance": "t42", "params": {"resource": "x"}}),
        );
        assert_eq!(claimed["ok"], true, "{claimed}");
        assert!(elsewhere.join(STATE_DIR).join("t42/claims.json").is_file());
        assert_eq!(
            tag_of("reg:5000/team/search:abc1234").as_deref(),
            Some("abc1234")
        );
        assert_eq!(tag_of("reg:5000/team/search"), None);
        assert_eq!(tag_of("reg/search@sha256:00"), None);
        assert_eq!(
            with_tag("reg:5000/team/search:abc1234", "fff"),
            "reg:5000/team/search:fff"
        );
        assert_eq!(with_tag("reg:5000/search", "fff"), "reg:5000/search:fff");
        assert_eq!(with_tag("reg/search@sha256:00", "fff"), "reg/search:fff");
        let listed = projects_of(
            &json!([{"Name": "p", "Status": "running(1)", "ConfigFiles": "/a/compose.yml,/a/dev.yml"}]),
        );
        assert_eq!(
            listed[0].config_files,
            vec!["/a/compose.yml".to_string(), "/a/dev.yml".to_string()]
        );
    }

    #[test]
    fn docker_s_own_words_become_protocol_codes() {
        let code = |said: &str| Failure::from(said.to_string()).code;
        assert_eq!(code("Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?"), "unavailable");
        assert_eq!(code("permission denied while trying to connect to the Docker daemon socket at unix:///var/run/docker.sock"), "needs_human");
        assert_eq!(
            code("docker is not installed: cannot run docker"),
            "needs_human"
        );
        let mut missing = DockerCli {
            program: "/nonexistent/docker-for-a-test".to_string(),
        };
        assert_eq!(
            Failure::from(missing.info().unwrap_err()).code,
            "needs_human"
        );
    }
}
