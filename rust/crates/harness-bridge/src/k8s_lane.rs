//! The k8s lane bridge: a provider of verifiable environments (protocol version 1) for lanes that are
//! Kubernetes namespaces.
//!
//! A lane is a namespace labelled `harness.dev/lane=<name>`; the task it serves is the label
//! `harness.dev/task=<task id>`. A label value is at most 63 characters, and a forked task's id is
//! longer: such an id is labelled by its digest (`task-<16 hex digits>`) and written whole in the
//! namespace's annotation `harness.dev/task`, which then names the owner. A service is a Deployment: its repository is the annotation
//! `harness.dev/repo` (else the Deployment's name), its commit the pod template's annotation
//! `harness.dev/commit` (else the tag of its first container's image). What a request to a service
//! reaches from the lane is the lane's Deployment when there is one, else the baseline namespace's:
//! that is what `identify` reports, so a service the task changed but the lane does not run shows the
//! baseline's commit and is told apart.
//!
//! Facts: `route.lane` = `<lane>`, or `<lane> (task <id>)` when a task owns it, versioned by the
//! namespace's `resourceVersion`; `code.<repo>` = the commit, with ` (rolling out: u of r updated)`
//! while the rollout is not complete and ` (baseline <namespace>)` when the lane does not run it,
//! versioned by the Deployment's `resourceVersion`.
//!
//! Nothing is locked. Every write is a JSON Patch whose first operation tests the object's
//! `resourceVersion`, so the API server applies it only to the version that was read: of two writers
//! anywhere, one wins and the other gets `conflict` with the version it must read again. Claims are
//! annotations on the lane's namespace, written the same way, with a fencing token that only grows; a
//! resource whose name cannot be part of an annotation key is keyed by a digest of it.
//!
//! A change to a Deployment's pod template starts a rollout. `prepare` and `compensate` of `code.<repo>`
//! wait for it, up to half the request's `deadline_s`, and answer either way: what was written is an
//! effect. A rollout that never completes (an image that cannot be pulled, no node to run on) stays
//! `rolling out` in what `identify` reads.
//!
//! [`Kube`] is what the bridge needs of a cluster: [`Kubectl`] runs `kubectl`; [`Snapshot`] reads and
//! writes a JSON file shaped like `kubectl get -o json`, for trying a spec and for tests. A snapshot
//! rolls out at once; a real cluster does not, and `identify` says so.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Map, Value};

pub const LANE_LABEL: &str = "harness.dev/lane";
pub const TASK_LABEL: &str = "harness.dev/task";
pub const REPO_ANNOTATION: &str = "harness.dev/repo";
pub const COMMIT_ANNOTATION: &str = "harness.dev/commit";
/// The owning task's whole id, when it is too long or not shaped to be a label value.
pub const TASK_ANNOTATION: &str = "harness.dev/task";
const CLAIM_PREFIX: &str = "harness.dev/claim.";
const FENCE_PREFIX: &str = "harness.dev/fence.";
const UNDO_PREFIX: &str = "k8s-lane:";

/// How the bridge finds lanes and the baseline.
#[derive(Debug, Clone, Default)]
pub struct Config {
    /// The namespace a service is reached in when the lane does not run it.
    pub baseline: String,
}

/// What the bridge needs of a cluster. `kind` is `namespace` or `deployment`.
pub trait Kube {
    /// One object (by `name`), or a list `{"items": [...]}` (no name), filtered by a label `selector`
    /// (`key` or `key=value`, comma separated). A named object that does not exist is an error.
    fn get(
        &mut self,
        kind: &str,
        namespace: Option<&str>,
        name: Option<&str>,
        selector: Option<&str>,
    ) -> Result<Value, String>;
    /// Apply a JSON Patch (RFC 6902) to one object, atomically: all of it or none. Returns the object.
    fn patch(
        &mut self,
        kind: &str,
        namespace: Option<&str>,
        name: &str,
        ops: &Value,
    ) -> Result<Value, String>;
}

/// The bridge's answer to one request, as a protocol v1 response.
pub fn serve(request: &Value, config: &Config, kube: &mut dyn Kube) -> Value {
    let op = text(request, "op");
    let version = request.get("v").and_then(Value::as_u64).unwrap_or(0);
    if version != 1 {
        return json!({"ok": false, "code": "unsupported", "error": format!("protocol {version}: the k8s lane bridge speaks 1")});
    }
    let answer = match op.as_str() {
        "discover" => discover(kube),
        "identify" | "observe" => identify(request, config, kube),
        "health" => health(config, kube),
        "prepare" => prepare(request, config, kube),
        "claim" => claim(request, config, kube),
        "unclaim" => unclaim(request, config, kube),
        "compensate" => compensate(request, kube),
        other => Err(Failure {
            code: "unsupported",
            error: format!("the k8s lane bridge does not offer `{other}`"),
        }),
    };
    answer.unwrap_or_else(
        |failure| json!({"ok": false, "code": failure.code, "error": failure.error}),
    )
}

/// Why an operation failed, as the protocol's `code` and a sentence. A cluster that cannot be read
/// is `unavailable`: the same request may succeed later.
struct Failure {
    code: &'static str,
    error: String,
}

impl From<String> for Failure {
    /// The API server refusing an object as invalid (HTTP 422) will refuse it again: that is
    /// `invalid`, not a reason to retry.
    fn from(error: String) -> Self {
        let code = if error.contains(" is invalid") || error.contains("Invalid value") {
            "invalid"
        } else {
            "unavailable"
        };
        Failure { code, error }
    }
}

/// Whether `text` may be a label value, or the name part of a label or annotation key: at most 63
/// characters, alphanumerics, `-`, `_` and `.`, beginning and ending with an alphanumeric. The
/// API server refuses anything else.
fn valid_name(text: &str) -> bool {
    text.len() <= 63
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        && text
            .bytes()
            .next()
            .is_none_or(|byte| byte.is_ascii_alphanumeric())
        && text
            .bytes()
            .last()
            .is_none_or(|byte| byte.is_ascii_alphanumeric())
}

/// A label or annotation key: an optional DNS-subdomain prefix and `/`, then a name.
fn valid_key(key: &str) -> bool {
    let (prefix, name) = key.split_once('/').unwrap_or(("", key));
    let label = |part: &str| {
        !part.is_empty()
            && valid_name(part)
            && part
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    };
    !name.is_empty()
        && valid_name(name)
        && (!key.contains('/') || (prefix.len() <= 253 && prefix.split('.').all(label)))
}

/// A stable digest of `text`, 16 hex digits (FNV-1a, 64 bits): a name for what cannot be one.
fn digest(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!("{hash:016x}")
}

/// The value of the task label for `task`: the id itself when it may be a label value, else its digest.
fn task_label(task: &str) -> String {
    if valid_name(task) {
        task.to_string()
    } else {
        format!("task-{}", digest(task))
    }
}

/// The task a lane's namespace is given to: the annotation when there is one, else the label.
fn owner(namespace: &Value) -> String {
    match at(namespace, &["metadata", "annotations", TASK_ANNOTATION]).as_str() {
        Some(task) if !task.is_empty() => task.to_string(),
        _ => at(namespace, &["metadata", "labels", TASK_LABEL])
            .as_str()
            .unwrap_or_default()
            .to_string(),
    }
}

/// The annotation key of a claim (`prefix` = [`CLAIM_PREFIX`]) or a fence on `resource`. A resource
/// that cannot be part of a key (`device/1`, a space, too long) is keyed by what of it can, and its digest.
fn resource_key(prefix: &str, resource: &str) -> String {
    let plain = format!("{prefix}{resource}");
    let fixed = prefix
        .rsplit_once('/')
        .map_or(prefix.len(), |(_, name)| name.len());
    if valid_name(&plain[prefix.len() - fixed..]) {
        return plain;
    }
    let kept: String = resource
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .take(63 - fixed - 17)
        .collect();
    format!("{prefix}{kept}-{}", digest(resource))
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

fn items(list: Value) -> Vec<Value> {
    match list.get("items") {
        Some(Value::Array(items)) => items.clone(),
        _ => Vec::new(),
    }
}

fn version(object: &Value) -> String {
    at(object, &["metadata", "resourceVersion"])
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn name_of(object: &Value) -> String {
    at(object, &["metadata", "name"])
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn discover(kube: &mut dyn Kube) -> Result<Value, Failure> {
    let mut lanes: Vec<String> = items(kube.get("namespace", None, None, Some(LANE_LABEL))?)
        .iter()
        .filter_map(|ns| {
            at(ns, &["metadata", "labels", LANE_LABEL])
                .as_str()
                .map(str::to_string)
        })
        .collect();
    lanes.sort();
    lanes.dedup();
    Ok(json!({"ok": true, "instances": lanes}))
}

fn health(config: &Config, kube: &mut dyn Kube) -> Result<Value, Failure> {
    kube.get("namespace", None, Some(&config.baseline), None)
        .map(|_| json!({"ok": true}))
        .map_err(|error| {
            Failure::from(format!(
                "the baseline namespace {} cannot be read: {error}",
                config.baseline
            ))
        })
}

/// The lane's namespace: the one named by `instance`, else the one the task owns. `None` when there
/// is neither.
fn lane_namespace(request: &Value, kube: &mut dyn Kube) -> Result<Option<Value>, Failure> {
    let instance = text(request, "instance");
    let task = text(request, "task");
    let selector = if !instance.is_empty() {
        if !valid_name(&instance) {
            // No namespace can carry it, and the API server refuses it in a selector.
            return Err(Failure {
                code: "not_found",
                error: format!("no lane {instance}: it cannot be the value of {LANE_LABEL}"),
            });
        }
        format!("{LANE_LABEL}={instance}")
    } else {
        if task.is_empty() {
            return Ok(None);
        }
        format!("{LANE_LABEL},{TASK_LABEL}={}", task_label(&task))
    };
    let mut found = items(kube.get("namespace", None, None, Some(&selector))?);
    if instance.is_empty() {
        // A digest labels a long id: the annotation says whose it is.
        found.retain(|namespace| owner(namespace) == task);
    }
    found.sort_by_key(name_of);
    match found.len() {
        0 if !instance.is_empty() => Err(Failure {
            code: "not_found",
            error: format!("no lane {instance}: no namespace is labelled {selector}"),
        }),
        0 => Ok(None),
        1 => Ok(found.pop()),
        _ => Err(Failure {
            code: "invalid",
            error: format!(
                "more than one namespace is labelled {selector}: {}",
                found.iter().map(name_of).collect::<Vec<_>>().join(", ")
            ),
        }),
    }
}

/// A service as the lane reaches it.
struct Service {
    repo: String,
    commit: String,
    /// Where the commit is written: `annotation` or `image`.
    source: &'static str,
    complete: Option<String>,
    deployment: Value,
}

fn service(deployment: &Value) -> Service {
    let repo = at(deployment, &["metadata", "annotations", REPO_ANNOTATION])
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| name_of(deployment));
    let annotated = at(
        deployment,
        &[
            "spec",
            "template",
            "metadata",
            "annotations",
            COMMIT_ANNOTATION,
        ],
    )
    .as_str();
    let image = at(deployment, &["spec", "template", "spec", "containers"])
        .get(0)
        .and_then(|container| container.get("image"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let (commit, source) = match annotated {
        Some(commit) => (commit.to_string(), "annotation"),
        None => (tag_of(image).unwrap_or_default(), "image"),
    };
    let wanted = at(deployment, &["spec", "replicas"]).as_u64().unwrap_or(1);
    let generation = at(deployment, &["metadata", "generation"])
        .as_u64()
        .unwrap_or(0);
    let observed = at(deployment, &["status", "observedGeneration"])
        .as_u64()
        .unwrap_or(0);
    let updated = at(deployment, &["status", "updatedReplicas"])
        .as_u64()
        .unwrap_or(0);
    let available = at(deployment, &["status", "availableReplicas"])
        .as_u64()
        .unwrap_or(0);
    let complete = if observed >= generation && updated >= wanted && available >= wanted {
        None
    } else {
        Some(format!(
            "rolling out: {updated} of {wanted} updated, {available} available"
        ))
    };
    Service {
        repo,
        commit,
        source,
        complete,
        deployment: deployment.clone(),
    }
}

/// `image` with its tag (or digest) replaced by `tag`. A `:` before the last `/` is a registry's port.
fn with_tag(image: &str, tag: &str) -> String {
    let repository = image
        .split_once('@')
        .map_or(image, |(repository, _)| repository);
    let name_from = repository.rfind('/').map_or(0, |slash| slash + 1);
    let base = match repository[name_from..].rfind(':') {
        Some(colon) => &repository[..name_from + colon],
        None => repository,
    };
    format!("{base}:{tag}")
}

/// The tag of an image reference: after the last `:` that comes after the last `/`. A digest has none.
fn tag_of(image: &str) -> Option<String> {
    if image.contains('@') {
        return None;
    }
    let last = image.rsplit('/').next().unwrap_or(image);
    last.rsplit_once(':').map(|(_, tag)| tag.to_string())
}

fn services(kube: &mut dyn Kube, namespace: &str) -> Result<BTreeMap<String, Service>, String> {
    let mut out = BTreeMap::new();
    for deployment in items(kube.get("deployment", Some(namespace), None, None)?) {
        let found = service(&deployment);
        out.insert(found.repo.clone(), found);
    }
    Ok(out)
}

fn fact(value: String, deployment_or_namespace: &Value) -> Value {
    json!({"value": value, "version": version(deployment_or_namespace)})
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

fn identify(request: &Value, config: &Config, kube: &mut dyn Kube) -> Result<Value, Failure> {
    let keys: Vec<String> = request
        .get("keys")
        .and_then(Value::as_array)
        .map(|keys| {
            keys.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let lane = lane_namespace(request, kube)?;
    let mut facts = Map::new();
    let mut instances = Vec::new();
    let mut reached: BTreeMap<String, Service> = BTreeMap::new();
    match &lane {
        Some(namespace) => {
            let name = at(namespace, &["metadata", "labels", LANE_LABEL])
                .as_str()
                .unwrap_or_default()
                .to_string();
            let owner = owner(namespace);
            let value = if owner.is_empty() {
                name.clone()
            } else {
                format!("{name} (task {owner})")
            };
            if wanted(&keys, "route.lane") {
                facts.insert("route.lane".to_string(), fact(value, namespace));
            }
            instances.push(name);
            reached = services(kube, &name_of(namespace))?;
        }
        None => {
            if wanted(&keys, "route.lane") {
                // Never the task id: `isolate = "task"` holds on a value that names it.
                facts.insert("route.lane".to_string(), json!({"value": format!("none (no namespace has {LANE_LABEL} and {TASK_LABEL} of this task)")}));
            }
        }
    }
    if !config.baseline.is_empty() {
        for (repo, mut found) in services(kube, &config.baseline)? {
            if !reached.contains_key(&repo) {
                found.complete = Some(format!("baseline {}", config.baseline));
                reached.insert(repo, found);
            }
        }
    }
    for (repo, found) in &reached {
        let key = format!("code.{repo}");
        if !wanted(&keys, &key) {
            continue;
        }
        let commit = if found.commit.is_empty() {
            "(no commit: annotate harness.dev/commit or tag the image)".to_string()
        } else {
            found.commit.clone()
        };
        let value = match &found.complete {
            None => commit,
            Some(note) => format!("{commit} ({note})"),
        };
        facts.insert(key, fact(value, &found.deployment));
    }
    let mut answer = json!({"ok": true, "facts": facts, "instances": instances});
    if text(request, "op") == "observe" {
        answer["satisfied"] = json!(true);
    }
    Ok(answer)
}

/// Apply `ops` to the object only if it is still at `expected`: the patch tests `resourceVersion`
/// first. A refusal is a conflict when the version moved, naming the version now.
fn apply(
    kube: &mut dyn Kube,
    kind: &str,
    namespace: Option<&str>,
    name: &str,
    expected: &str,
    ops: Vec<Value>,
) -> Result<Result<Value, (String, String)>, String> {
    let mut patch =
        vec![json!({"op": "test", "path": "/metadata/resourceVersion", "value": expected})];
    patch.extend(ops);
    match kube.patch(kind, namespace, name, &Value::Array(patch)) {
        Ok(object) => Ok(Ok(object)),
        Err(error) => {
            let now = kube
                .get(kind, namespace, Some(name), None)
                .map(|object| version(&object))
                .unwrap_or_default();
            if now != expected {
                Ok(Err((now, error)))
            } else {
                Err(error)
            }
        }
    }
}

fn pointer(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

fn conflict(key: &str, now: &str) -> Value {
    json!({"ok": false, "code": "conflict", "conflict": {key: now}, "error": format!("{key} changed: it is at version {now} now; read it again")})
}

/// An undo effect carries what it restores, so `compensate` needs nothing kept elsewhere.
fn undo_effect(what: String, undo: Value) -> Value {
    let id = format!("{UNDO_PREFIX}{}", hex(&undo.to_string()));
    json!({"id": id, "what": what, "kind": "undo"})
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
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

fn claim_of(namespace: &Value, resource: &str) -> Option<(String, String)> {
    let held = at(
        namespace,
        &[
            "metadata",
            "annotations",
            &resource_key(CLAIM_PREFIX, resource),
        ],
    )
    .as_str()?;
    let (task, token) = held.split_once(' ')?;
    Some((task.to_string(), token.to_string()))
}

/// The namespace claims live on: the lane's, else the baseline's.
fn claims_namespace(
    request: &Value,
    config: &Config,
    kube: &mut dyn Kube,
) -> Result<Value, Failure> {
    match lane_namespace(request, kube)? {
        Some(namespace) => Ok(namespace),
        None => Ok(kube.get("namespace", None, Some(&config.baseline), None)?),
    }
}

/// One string at a JSON pointer of an object, changed from `old` to `new`; empty is absent.
fn change(path: String, old: String, new: String) -> Value {
    json!({"path": path, "old": old, "new": new})
}

/// The JSON Patch operations that make each change's `field` (`new`, or `old` to undo) so in `object`:
/// an empty value removes the member, any other adds or replaces it, making a map that is missing
/// first (a namespace made by `kubectl create` has no annotations).
fn change_ops(object: &Value, changes: &[Value], field: &str) -> Vec<Value> {
    let mut ops = Vec::new();
    let mut made: Vec<String> = Vec::new();
    for change in changes {
        let (path, value) = (text(change, "path"), text(change, field));
        let present = object.pointer(&path).is_some();
        if value.is_empty() {
            if present {
                ops.push(json!({"op": "remove", "path": path}));
            }
            continue;
        }
        let parent = path
            .rsplit_once('/')
            .map(|(parent, _)| parent.to_string())
            .unwrap_or_default();
        if !parent.is_empty()
            && object.pointer(&parent).is_none_or(Value::is_null)
            && !made.contains(&parent)
        {
            ops.push(json!({"op": "add", "path": parent, "value": {}}));
            made.push(parent);
        }
        ops.push(json!({"op": "add", "path": path, "value": value}));
    }
    ops
}

/// After a write to a Deployment's pod template, wait for its rollout: up to half the request's
/// deadline, so the answer still comes in time. `None` once it is complete, else what it is at.
fn settle(request: &Value, kube: &mut dyn Kube, namespace: &str, name: &str) -> Option<String> {
    let budget = std::time::Duration::from_millis(
        request
            .get("deadline_s")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            * 500,
    );
    let started = std::time::Instant::now();
    loop {
        let note = match kube.get("deployment", Some(namespace), Some(name), None) {
            Ok(deployment) => service(&deployment).complete?,
            Err(error) => error,
        };
        if started.elapsed() >= budget {
            return Some(note);
        }
        std::thread::sleep(ROLLOUT_POLL);
    }
}

/// How often `settle` reads a rollout again.
const ROLLOUT_POLL: std::time::Duration = std::time::Duration::from_millis(250);

fn prepare(request: &Value, config: &Config, kube: &mut dyn Kube) -> Result<Value, Failure> {
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    // A write under a claim names its token: a token that is not the claim's now is refused.
    let resource = text(&params, "resource");
    let token = text(request, "token");
    if !resource.is_empty() && !token.is_empty() {
        let namespace = claims_namespace(request, config, kube)?;
        let held = claim_of(&namespace, &resource)
            .map(|(_, token)| token)
            .unwrap_or_default();
        if held != token {
            return Ok(
                json!({"ok": false, "code": "conflict", "conflict": {format!("claim.{resource}"): held},
                "error": format!("token {token} is not the claim on {resource} (it is {})", if held.is_empty() { "unclaimed".to_string() } else { held })}),
            );
        }
    }
    let lane = lane_namespace(request, kube)?;
    let lane_name = lane.as_ref().map(name_of);
    // Versions the caller read: any that moved is a conflict before anything is written.
    let expected: BTreeMap<String, String> = request
        .get("if_version")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .map(|(key, value)| (key.clone(), value.as_str().unwrap_or_default().to_string()))
                .collect()
        })
        .unwrap_or_default();
    let now = identify(
        &json!({"op": "identify", "instance": text(request, "instance"), "task": text(request, "task")}),
        config,
        kube,
    )?;
    for (key, version) in &expected {
        let current = at(&now, &["facts", key, "version"])
            .as_str()
            .unwrap_or_default();
        if current != version {
            return Ok(conflict(key, current));
        }
    }
    let key = text(&params, "key");
    if key.is_empty() {
        return Ok(json!({"ok": true}));
    }
    let value = text(&params, "value");
    let (kind, namespace, object, mut what, changes) = if let Some(repo) = key.strip_prefix("code.")
    {
        let Some(namespace) = lane_name.clone() else {
            return Ok(
                json!({"ok": false, "code": "not_found", "error": "no lane to deploy into: name an instance, or label a lane for the task"}),
            );
        };
        let lane_services = services(kube, &namespace)?;
        let Some(found) = lane_services.get(repo) else {
            return Ok(
                json!({"ok": false, "code": "refused", "error": format!("lane {namespace} does not run {repo}: deploying it there is the pipeline's job")}),
            );
        };
        let (path, old, new) = match found.source {
            "annotation" => (
                format!(
                    "/spec/template/metadata/annotations/{}",
                    pointer(COMMIT_ANNOTATION)
                ),
                found.commit.clone(),
                value.clone(),
            ),
            _ => {
                let image = at(
                    &found.deployment,
                    &["spec", "template", "spec", "containers"],
                )[0]["image"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let tagged = with_tag(&image, &value);
                (
                    "/spec/template/spec/containers/0/image".to_string(),
                    image,
                    tagged,
                )
            }
        };
        let what = format!(
            "{repo} in {namespace} set to {value} (was {})",
            found.commit
        );
        (
            "deployment",
            Some(namespace),
            found.deployment.clone(),
            what,
            vec![change(path, old, new)],
        )
    } else if key == "route.lane" {
        let Some(namespace) = lane.clone() else {
            return Ok(
                json!({"ok": false, "code": "not_found", "error": "no lane to give: name an instance"}),
            );
        };
        let was = owner(&namespace);
        let label = at(&namespace, &["metadata", "labels", TASK_LABEL])
            .as_str()
            .unwrap_or_default()
            .to_string();
        let annotation = at(&namespace, &["metadata", "annotations", TASK_ANNOTATION])
            .as_str()
            .unwrap_or_default()
            .to_string();
        let new_label = if value.is_empty() {
            String::new()
        } else {
            task_label(&value)
        };
        let new_annotation = if new_label == value {
            String::new()
        } else {
            value.clone()
        };
        let changes: Vec<Value> = [
            change(
                format!("/metadata/labels/{}", pointer(TASK_LABEL)),
                label,
                new_label,
            ),
            change(
                format!("/metadata/annotations/{}", pointer(TASK_ANNOTATION)),
                annotation,
                new_annotation,
            ),
        ]
        .into_iter()
        .filter(|change| change["old"] != change["new"])
        .collect();
        let what = format!(
            "lane {} given to {value} (was {})",
            name_of(&namespace),
            if was.is_empty() { "nobody" } else { &was }
        );
        ("namespace", None, namespace, what, changes)
    } else {
        return Ok(
            json!({"ok": false, "code": "unsupported", "error": format!("the k8s lane bridge prepares code.<repo> and route.lane, not {key}")}),
        );
    };
    let name = name_of(&object);
    let ops = change_ops(&object, &changes, "new");
    match apply(
        kube,
        kind,
        namespace.as_deref(),
        &name,
        &version(&object),
        ops,
    )? {
        Ok(_) => {}
        Err((now, _)) => return Ok(conflict(&key, &now)),
    }
    if let (Some(namespace), true) = (&namespace, kind == "deployment") {
        if let Some(note) = settle(request, kube, namespace, &name) {
            what.push_str(&format!("; {note}"));
        }
    }
    let undo = json!({"kind": kind, "namespace": namespace.unwrap_or_default(), "name": name, "changes": changes});
    Ok(json!({"ok": true, "effects": [undo_effect(what, undo)]}))
}

fn compensate(request: &Value, kube: &mut dyn Kube) -> Result<Value, Failure> {
    let token = text(request, "token");
    let Some(undo) = token
        .strip_prefix(UNDO_PREFIX)
        .and_then(unhex)
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return Ok(
            json!({"ok": false, "code": "not_found", "error": format!("{token} is not an effect of the k8s lane bridge")}),
        );
    };
    let kind = text(&undo, "kind");
    let namespace = text(&undo, "namespace");
    let namespace = if namespace.is_empty() {
        None
    } else {
        Some(namespace.as_str())
    };
    let name = text(&undo, "name");
    // An effect of an earlier bridge changed one path, written beside `kind`.
    let changes = match undo.get("changes").and_then(Value::as_array) {
        Some(changes) => changes.clone(),
        None => vec![change(
            text(&undo, "path"),
            text(&undo, "old"),
            text(&undo, "new"),
        )],
    };
    let object = kube.get(&kind, namespace, Some(&name), None)?;
    let current = |change: &Value| {
        object
            .pointer(&text(change, "path"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    if changes
        .iter()
        .all(|change| current(change) == text(change, "old"))
    {
        // Undone already: a second compensate changes nothing and reports nothing.
        return Ok(json!({"ok": true}));
    }
    if let Some(moved) = changes
        .iter()
        .find(|change| current(change) != text(change, "new"))
    {
        let (path, now, new) = (text(moved, "path"), current(moved), text(moved, "new"));
        return Ok(
            json!({"ok": false, "code": "conflict", "conflict": {path.clone(): now},
            "error": format!("{name} {path} is {now} now, not {new}: someone changed it since; undoing would overwrite them")}),
        );
    }
    let ops = change_ops(&object, &changes, "old");
    if let Err((now, _)) = apply(kube, &kind, namespace, &name, &version(&object), ops)? {
        return Ok(conflict(&text(&changes[0], "path"), &now));
    }
    if let (Some(namespace), "deployment") = (namespace, kind.as_str()) {
        // The undo is done once written; waiting lets the next read see the rollout through.
        let _ = settle(request, kube, namespace, &name);
    }
    Ok(json!({"ok": true}))
}

fn claim(request: &Value, config: &Config, kube: &mut dyn Kube) -> Result<Value, Failure> {
    let resource = text(request.get("params").unwrap_or(&Value::Null), "resource");
    if resource.is_empty() {
        return Ok(
            json!({"ok": false, "code": "invalid", "error": "a claim names params.resource"}),
        );
    }
    let namespace = claims_namespace(request, config, kube)?;
    if let Some((task, _)) = claim_of(&namespace, &resource) {
        return Ok(
            json!({"ok": false, "code": "held", "error": format!("{resource} is claimed by {task}")}),
        );
    }
    let fence_key = resource_key(FENCE_PREFIX, &resource);
    let fence = at(&namespace, &["metadata", "annotations", &fence_key])
        .as_str()
        .and_then(|n| n.parse::<u64>().ok())
        .unwrap_or(0)
        + 1;
    let task = text(request, "task");
    let holder = if task.is_empty() {
        "unknown".to_string()
    } else {
        task
    };
    let annotation = |key: &str, value: String| {
        change(
            format!("/metadata/annotations/{}", pointer(key)),
            String::new(),
            value,
        )
    };
    let changes = [
        annotation(
            &resource_key(CLAIM_PREFIX, &resource),
            format!("{holder} {fence}"),
        ),
        annotation(&fence_key, fence.to_string()),
    ];
    let name = name_of(&namespace);
    Ok(
        match apply(
            kube,
            "namespace",
            None,
            &name,
            &version(&namespace),
            change_ops(&namespace, &changes, "new"),
        )? {
            Ok(_) => {
                json!({"ok": true, "claim": {"resource": resource, "token": fence.to_string(), "expires": ""}})
            }
            Err((now, _)) => {
                json!({"ok": false, "code": "conflict", "conflict": {format!("claim.{resource}"): now}, "error": format!("{name} changed while claiming {resource}; claim again")})
            }
        },
    )
}

fn unclaim(request: &Value, config: &Config, kube: &mut dyn Kube) -> Result<Value, Failure> {
    let resource = text(request.get("params").unwrap_or(&Value::Null), "resource");
    let token = text(request, "token");
    let namespace = claims_namespace(request, config, kube)?;
    let Some((_, held)) = claim_of(&namespace, &resource) else {
        return Ok(json!({"ok": true}));
    };
    if held != token {
        return Ok(
            json!({"ok": false, "code": "conflict", "conflict": {format!("claim.{resource}"): held}, "error": format!("token {token} is not the claim on {resource} (it is {held})")}),
        );
    }
    let path = format!(
        "/metadata/annotations/{}",
        pointer(&resource_key(CLAIM_PREFIX, &resource))
    );
    let name = name_of(&namespace);
    Ok(
        match apply(
            kube,
            "namespace",
            None,
            &name,
            &version(&namespace),
            vec![json!({"op": "remove", "path": path})],
        )? {
            Ok(_) => json!({"ok": true}),
            Err((now, _)) => {
                json!({"ok": false, "code": "conflict", "conflict": {format!("claim.{resource}"): now}, "error": format!("{name} changed while unclaiming; read it again")})
            }
        },
    )
}

/// A cluster reached through `kubectl`.
pub struct Kubectl {
    pub program: String,
    pub context: String,
}

impl Kubectl {
    fn run(&self, args: &[String]) -> Result<Value, String> {
        let mut command = Command::new(&self.program);
        if !self.context.is_empty() {
            command.arg("--context").arg(&self.context);
        }
        let output = command
            .args(args)
            .output()
            .map_err(|error| format!("cannot run {}: {error}", self.program))?;
        if !output.status.success() {
            return Err(format!(
                "kubectl {}: {}",
                args.first().map(String::as_str).unwrap_or_default(),
                said(&output.stderr)
            ));
        }
        serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("{} printed no JSON: {error}", self.program))
    }
}

/// What kubectl said on failing, on one line. The API server's reason may take several (`The
/// Namespace "x" is invalid:` then `* metadata.annotations: Invalid value: ...`): all of them count.
fn said(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() {
        "no message".to_string()
    } else {
        lines.join(" ")
    }
}

fn plural(kind: &str) -> String {
    format!("{kind}s")
}

impl Kube for Kubectl {
    fn get(
        &mut self,
        kind: &str,
        namespace: Option<&str>,
        name: Option<&str>,
        selector: Option<&str>,
    ) -> Result<Value, String> {
        let mut args = vec!["get".to_string(), plural(kind)];
        if let Some(name) = name {
            args.push(name.to_string());
        }
        if let Some(namespace) = namespace {
            args.extend(["-n".to_string(), namespace.to_string()]);
        }
        if let Some(selector) = selector {
            args.extend(["-l".to_string(), selector.to_string()]);
        }
        args.extend(["-o".to_string(), "json".to_string()]);
        self.run(&args)
    }

    fn patch(
        &mut self,
        kind: &str,
        namespace: Option<&str>,
        name: &str,
        ops: &Value,
    ) -> Result<Value, String> {
        let mut args = vec!["patch".to_string(), kind.to_string(), name.to_string()];
        if let Some(namespace) = namespace {
            args.extend(["-n".to_string(), namespace.to_string()]);
        }
        args.extend([
            "--type=json".to_string(),
            "-p".to_string(),
            ops.to_string(),
            "-o".to_string(),
            "json".to_string(),
        ]);
        self.run(&args)
    }
}

/// A cluster kept in a JSON file: `{"revision": n, "namespaces": [...], "deployments": [...]}`, each
/// object shaped like `kubectl get -o json`. A patch is applied under a lock file, so two processes
/// writing it behave like two clients of one API server. A change to `spec` rolls out at once.
pub struct Snapshot {
    pub path: PathBuf,
}

impl Snapshot {
    fn read(&self) -> Result<Value, String> {
        let text = std::fs::read_to_string(&self.path)
            .map_err(|error| format!("{}: {error}", self.path.display()))?;
        serde_json::from_str(&text)
            .map_err(|error| format!("{} is not a cluster snapshot: {error}", self.path.display()))
    }

    fn write(&self, cluster: &Value) -> Result<(), String> {
        let temporary = self.path.with_extension("json.new");
        std::fs::write(
            &temporary,
            serde_json::to_string_pretty(cluster).unwrap_or_default(),
        )
        .and_then(|()| std::fs::rename(&temporary, &self.path))
        .map_err(|error| format!("{}: {error}", self.path.display()))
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
}

fn collection(kind: &str) -> Result<&'static str, String> {
    match kind {
        "namespace" => Ok("namespaces"),
        "deployment" => Ok("deployments"),
        other => Err(format!(
            "a snapshot holds namespaces and deployments, not {other}"
        )),
    }
}

fn selected(object: &Value, selector: Option<&str>) -> bool {
    let Some(selector) = selector else {
        return true;
    };
    selector
        .split(',')
        .filter(|term| !term.is_empty())
        .all(|term| {
            let labels = at(object, &["metadata", "labels"]);
            match term.split_once('=') {
                Some((key, value)) => labels.get(key).and_then(Value::as_str) == Some(value),
                None => labels.get(term).is_some(),
            }
        })
}

fn same_place(object: &Value, namespace: Option<&str>, name: Option<&str>) -> bool {
    namespace
        .is_none_or(|namespace| at(object, &["metadata", "namespace"]).as_str() == Some(namespace))
        && name.is_none_or(|name| name_of(object) == name)
}

impl Kube for Snapshot {
    fn get(
        &mut self,
        kind: &str,
        namespace: Option<&str>,
        name: Option<&str>,
        selector: Option<&str>,
    ) -> Result<Value, String> {
        let cluster = self.read()?;
        let list: Vec<Value> = at(&cluster, &[collection(kind)?])
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|object| same_place(object, namespace, name) && selected(object, selector))
            .collect();
        match name {
            Some(name) => list
                .into_iter()
                .next()
                .ok_or_else(|| format!("{kind} {name} not found")),
            None => Ok(json!({"items": list})),
        }
    }

    fn patch(
        &mut self,
        kind: &str,
        namespace: Option<&str>,
        name: &str,
        ops: &Value,
    ) -> Result<Value, String> {
        let key = collection(kind)?;
        self.locked(|snapshot| {
            let mut cluster = snapshot.read()?;
            let revision = at(&cluster, &["revision"]).as_u64().unwrap_or(0) + 1;
            let objects = cluster
                .get_mut(key)
                .and_then(Value::as_array_mut)
                .ok_or_else(|| format!("no {key} in the snapshot"))?;
            let object = objects
                .iter_mut()
                .find(|object| same_place(object, namespace, Some(name)))
                .ok_or_else(|| format!("{kind} {name} not found"))?;
            let mut changed = object.clone();
            let mut spec = false;
            for op in ops.as_array().cloned().unwrap_or_default() {
                let path = text(&op, "path");
                spec |= path.starts_with("/spec");
                json_patch(&mut changed, &text(&op, "op"), &path, op.get("value"))?;
            }
            invalid_metadata(&changed).map_or(Ok(()), |why| {
                Err(format!("The {kind} \"{name}\" is invalid: {why}"))
            })?;
            changed["metadata"]["resourceVersion"] = json!(revision.to_string());
            if spec {
                let generation = at(&changed, &["metadata", "generation"])
                    .as_u64()
                    .unwrap_or(1)
                    + 1;
                let replicas = at(&changed, &["spec", "replicas"]).as_u64().unwrap_or(1);
                changed["metadata"]["generation"] = json!(generation);
                changed["status"] = json!({"observedGeneration": generation, "replicas": replicas,
                    "updatedReplicas": replicas, "availableReplicas": replicas});
            }
            *object = changed.clone();
            cluster["revision"] = json!(revision);
            snapshot.write(&cluster)?;
            Ok(changed)
        })
    }
}

/// What the API server would refuse in an object's labels and annotations, as it says it: a key that
/// is not a qualified name, a label value that is not 63 characters or fewer of the allowed ones.
fn invalid_metadata(object: &Value) -> Option<String> {
    for (field, metadata) in [
        ("metadata", at(object, &["metadata"])),
        (
            "spec.template.metadata",
            at(object, &["spec", "template", "metadata"]),
        ),
    ] {
        for (map, values) in [("labels", true), ("annotations", false)] {
            let Some(entries) = metadata.get(map).and_then(Value::as_object) else {
                continue;
            };
            for (key, value) in entries {
                if !valid_key(key) {
                    return Some(format!(
                        "{field}.{map}: Invalid value: \"{key}\": not a qualified name"
                    ));
                }
                let value = value.as_str().unwrap_or_default();
                if values && !valid_name(value) {
                    return Some(format!("{field}.{map}: Invalid value: \"{value}\": a label value is 63 characters or fewer of [A-Za-z0-9_.-]"));
                }
            }
        }
    }
    None
}

/// One operation of RFC 6902 on `document`, for the paths a snapshot needs (objects and array
/// indexes). `test` fails unless the value there is equal.
fn json_patch(
    document: &mut Value,
    op: &str,
    path: &str,
    value: Option<&Value>,
) -> Result<(), String> {
    let (parent, last) = path
        .rsplit_once('/')
        .ok_or_else(|| format!("{path} is not a JSON pointer"))?;
    let last = last.replace("~1", "/").replace("~0", "~");
    if op == "test" {
        return if document.pointer(path) == value {
            Ok(())
        } else {
            Err(format!("test of {path} failed"))
        };
    }
    let target = document
        .pointer_mut(parent)
        .ok_or_else(|| format!("{parent} does not exist"))?;
    match (op, target) {
        ("add" | "replace", Value::Object(map)) => {
            if op == "replace" && !map.contains_key(&last) {
                return Err(format!("{path} does not exist"));
            }
            map.insert(last, value.cloned().unwrap_or(Value::Null));
        }
        ("remove", Value::Object(map)) => {
            map.remove(&last)
                .ok_or_else(|| format!("{path} does not exist"))?;
        }
        ("add" | "replace", Value::Array(array)) => {
            let index: usize = last.parse().map_err(|_| format!("{path}: not an index"))?;
            let slot = array
                .get_mut(index)
                .ok_or_else(|| format!("{path} does not exist"))?;
            *slot = value.cloned().unwrap_or(Value::Null);
        }
        (op, _) => return Err(format!("{op} at {path} is not supported here")),
    }
    Ok(())
}

/// Read a request line, answer it, for `harness testbed serve k8s-lane`.
pub fn serve_line(line: &str, config: &Config, kube: &mut dyn Kube) -> String {
    let response = match serde_json::from_str::<Value>(line.trim()) {
        Ok(request) => serve(&request, config, kube),
        Err(error) => {
            json!({"ok": false, "code": "invalid", "error": format!("not a protocol request: {error}")})
        }
    };
    response.to_string()
}

/// The snapshot at `path`, for a caller that names a file.
pub fn snapshot(path: &Path) -> Snapshot {
    Snapshot {
        path: path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deployment(namespace: &str, name: &str, image: &str, rv: &str) -> Value {
        json!({"metadata": {"name": name, "namespace": namespace, "resourceVersion": rv, "generation": 1},
               "spec": {"replicas": 1, "template": {"metadata": {}, "spec": {"containers": [{"name": name, "image": image}]}}},
               "status": {"observedGeneration": 1, "replicas": 1, "updatedReplicas": 1, "availableReplicas": 1}})
    }

    fn world(tag: &str) -> (PathBuf, Snapshot, Config) {
        let dir = std::env::temp_dir().join(format!("k8s-lane-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cluster.json");
        let cluster = json!({
            "revision": 100,
            "namespaces": [
                {"metadata": {"name": "staging", "resourceVersion": "1"}},
                {"metadata": {"name": "lane-t42", "resourceVersion": "2", "labels": {LANE_LABEL: "t42", TASK_LABEL: "T-1"}}},
                {"metadata": {"name": "lane-t43", "resourceVersion": "3", "labels": {LANE_LABEL: "t43"}}}
            ],
            "deployments": [
                deployment("staging", "search", "reg/search:base111", "10"),
                deployment("staging", "booking", "reg/booking:base222", "11"),
                deployment("lane-t42", "search", "reg/search:abc1234", "12"),
            ]
        });
        std::fs::write(&path, cluster.to_string()).unwrap();
        (
            dir,
            Snapshot { path },
            Config {
                baseline: "staging".to_string(),
            },
        )
    }

    fn ask(kube: &mut Snapshot, config: &Config, mut request: Value) -> Value {
        if request.get("v").is_none() {
            request["v"] = json!(1);
        }
        serve(&request, config, kube)
    }

    #[test]
    fn another_protocol_version_or_an_unknown_operation_is_unsupported() {
        let (_dir, mut kube, config) = world("version");
        let later = ask(&mut kube, &config, json!({"v": 2, "op": "identify"}));
        assert_eq!(
            (later["ok"].clone(), later["code"].clone()),
            (json!(false), json!("unsupported"))
        );
        let unknown = ask(
            &mut kube,
            &config,
            json!({"op": "frobnicate", "x_future": 1}),
        );
        assert_eq!(unknown["code"], "unsupported");
        let grown = ask(
            &mut kube,
            &config,
            json!({"op": "discover", "x_future": {"a": 1}}),
        );
        assert_eq!(grown["ok"], true, "a field it does not know is ignored");
    }

    #[test]
    fn a_task_s_lane_is_found_by_its_label_and_a_service_it_does_not_run_comes_from_the_baseline() {
        let (_dir, mut kube, config) = world("identify");
        let found = ask(&mut kube, &config, json!({"op": "identify", "task": "T-1"}));
        assert_eq!(found["ok"], true, "{found}");
        assert_eq!(found["instances"], json!(["t42"]));
        assert_eq!(found["facts"]["route.lane"]["value"], "t42 (task T-1)");
        assert_eq!(found["facts"]["code.search"]["value"], "abc1234");
        assert_eq!(found["facts"]["code.search"]["version"], "12");
        assert_eq!(
            found["facts"]["code.booking"]["value"],
            "base222 (baseline staging)"
        );
        let only = ask(
            &mut kube,
            &config,
            json!({"op": "identify", "task": "T-1", "keys": ["code.*"]}),
        );
        assert!(only["facts"].get("route.lane").is_none(), "{only}");
        let none = ask(&mut kube, &config, json!({"op": "identify", "task": "T-9"}));
        let value = none["facts"]["route.lane"]["value"].as_str().unwrap();
        assert!(
            value.starts_with("none") && !value.contains("T-9"),
            "{none}"
        );
    }

    #[test]
    fn a_rollout_that_is_not_complete_is_not_reported_as_the_commit() {
        let (_dir, mut kube, config) = world("rollout");
        let mut cluster: Value =
            serde_json::from_str(&std::fs::read_to_string(&kube.path).unwrap()).unwrap();
        cluster["deployments"][2]["status"]["updatedReplicas"] = json!(0);
        std::fs::write(&kube.path, cluster.to_string()).unwrap();
        let found = ask(
            &mut kube,
            &config,
            json!({"op": "identify", "instance": "t42"}),
        );
        assert_eq!(
            found["facts"]["code.search"]["value"],
            "abc1234 (rolling out: 0 of 1 updated, 1 available)"
        );
    }

    #[test]
    fn a_write_at_a_version_that_moved_is_a_conflict_and_changes_nothing() {
        let (_dir, mut kube, config) = world("conflict");
        let stale = ask(
            &mut kube,
            &config,
            json!({"op": "prepare", "instance": "t42",
            "if_version": {"code.search": "11"}, "params": {"key": "code.search", "value": "fff0000"}}),
        );
        assert_eq!(stale["ok"], false);
        assert_eq!(stale["conflict"]["code.search"], "12");
        // Between the read and the write, another client changes the Deployment: the server refuses.
        let raced = apply(
            &mut kube,
            "deployment",
            Some("lane-t42"),
            "search",
            "11",
            vec![],
        )
        .unwrap();
        assert_eq!(raced.unwrap_err().0, "12");
        let found = ask(
            &mut kube,
            &config,
            json!({"op": "identify", "instance": "t42", "keys": ["code.search"]}),
        );
        assert_eq!(found["facts"]["code.search"]["value"], "abc1234");
    }

    #[test]
    fn a_commit_in_the_pod_template_annotation_is_written_at_its_escaped_pointer() {
        let (_dir, mut kube, config) = world("annotated");
        let path = format!(
            "/spec/template/metadata/annotations/{}",
            pointer(COMMIT_ANNOTATION)
        );
        assert_eq!(
            path,
            "/spec/template/metadata/annotations/harness.dev~1commit"
        );
        let rv = version(
            &kube
                .get("deployment", Some("lane-t42"), Some("search"), None)
                .unwrap(),
        );
        kube.patch("deployment", Some("lane-t42"), "search", &json!([{"op": "test", "path": "/metadata/resourceVersion", "value": rv},
            {"op": "add", "path": "/spec/template/metadata/annotations", "value": {COMMIT_ANNOTATION: "abc1234"}}])).unwrap();
        let prepared = ask(
            &mut kube,
            &config,
            json!({"op": "prepare", "instance": "t42", "params": {"key": "code.search", "value": "fff0000"}}),
        );
        assert_eq!(prepared["ok"], true, "{prepared}");
        let deployment = kube
            .get("deployment", Some("lane-t42"), Some("search"), None)
            .unwrap();
        assert_eq!(deployment.pointer(&path), Some(&json!("fff0000")));
        assert_eq!(
            deployment["spec"]["template"]["spec"]["containers"][0]["image"], "reg/search:abc1234",
            "only the annotation moves"
        );
        assert_eq!(
            ask(
                &mut kube,
                &config,
                json!({"op": "compensate", "token": prepared["effects"][0]["id"]})
            ),
            json!({"ok": true})
        );
        let read = ask(
            &mut kube,
            &config,
            json!({"op": "identify", "instance": "t42", "keys": ["code.search"]}),
        );
        assert_eq!(read["facts"]["code.search"]["value"], "abc1234");
    }

    #[test]
    fn a_prepared_commit_is_read_back_and_compensated_once() {
        let (_dir, mut kube, config) = world("prepare");
        let prepared = ask(
            &mut kube,
            &config,
            json!({"op": "prepare", "instance": "t42",
            "if_version": {"code.search": "12"}, "params": {"key": "code.search", "value": "fff0000"}}),
        );
        assert_eq!(prepared["ok"], true, "{prepared}");
        let effect = prepared["effects"][0].clone();
        assert_eq!(effect["kind"], "undo");
        let read = ask(
            &mut kube,
            &config,
            json!({"op": "identify", "instance": "t42", "keys": ["code.search"]}),
        );
        assert_eq!(read["facts"]["code.search"]["value"], "fff0000");
        let undone = ask(
            &mut kube,
            &config,
            json!({"op": "compensate", "instance": "t42", "token": effect["id"]}),
        );
        assert_eq!(undone, json!({"ok": true}));
        let read = ask(
            &mut kube,
            &config,
            json!({"op": "identify", "instance": "t42", "keys": ["code.search"]}),
        );
        assert_eq!(read["facts"]["code.search"]["value"], "abc1234");
        assert_eq!(
            ask(
                &mut kube,
                &config,
                json!({"op": "compensate", "token": effect["id"]})
            ),
            json!({"ok": true})
        );
    }

    #[test]
    fn an_undo_over_someone_else_s_change_is_refused() {
        let (_dir, mut kube, config) = world("undo-over");
        let prepared = ask(
            &mut kube,
            &config,
            json!({"op": "prepare", "instance": "t42", "params": {"key": "code.search", "value": "fff0000"}}),
        );
        ask(
            &mut kube,
            &config,
            json!({"op": "prepare", "instance": "t42", "params": {"key": "code.search", "value": "eee0000"}}),
        );
        let undone = ask(
            &mut kube,
            &config,
            json!({"op": "compensate", "token": prepared["effects"][0]["id"]}),
        );
        assert_eq!(undone["ok"], false);
        assert!(
            undone["error"]
                .as_str()
                .unwrap()
                .contains("someone changed it since"),
            "{undone}"
        );
    }

    #[test]
    fn one_claim_of_a_resource_wins_its_token_grows_and_a_stale_token_is_refused() {
        let (_dir, mut kube, config) = world("claim");
        let first = ask(
            &mut kube,
            &config,
            json!({"op": "claim", "instance": "t43", "task": "T-2", "params": {"resource": "device-1"}}),
        );
        assert_eq!(first["claim"]["token"], "1", "{first}");
        let second = ask(
            &mut kube,
            &config,
            json!({"op": "claim", "instance": "t43", "task": "T-3", "params": {"resource": "device-1"}}),
        );
        assert_eq!(second["ok"], false);
        assert!(
            second["error"].as_str().unwrap().contains("claimed by T-2"),
            "{second}"
        );
        assert_eq!(second["code"], "held");
        let fenced = ask(
            &mut kube,
            &config,
            json!({"op": "prepare", "instance": "t43", "token": "0", "params": {"resource": "device-1"}}),
        );
        assert_eq!(fenced["ok"], false);
        assert_eq!(
            ask(
                &mut kube,
                &config,
                json!({"op": "unclaim", "instance": "t43", "token": "1", "params": {"resource": "device-1"}})
            ),
            json!({"ok": true})
        );
        let again = ask(
            &mut kube,
            &config,
            json!({"op": "claim", "instance": "t43", "params": {"resource": "device-1"}}),
        );
        assert_eq!(
            again["claim"]["token"], "2",
            "a fencing token never goes back"
        );
    }

    #[test]
    fn lanes_are_discovered_and_an_unknown_lane_or_operation_is_refused() {
        let (_dir, mut kube, config) = world("discover");
        assert_eq!(
            ask(&mut kube, &config, json!({"op": "discover"}))["instances"],
            json!(["t42", "t43"])
        );
        assert_eq!(
            ask(&mut kube, &config, json!({"op": "health"})),
            json!({"ok": true})
        );
        let unknown = ask(
            &mut kube,
            &config,
            json!({"op": "identify", "instance": "t99"}),
        );
        assert_eq!(unknown["ok"], false);
        assert_eq!(ask(&mut kube, &config, json!({"op": "act"}))["ok"], false);
    }

    #[test]
    fn an_image_tag_is_read_after_the_registry_port_and_a_digest_has_none() {
        assert_eq!(
            tag_of("reg:5000/team/search:abc1234").as_deref(),
            Some("abc1234")
        );
        assert_eq!(tag_of("reg:5000/team/search"), None);
        assert_eq!(tag_of("reg/search@sha256:00"), None);
    }

    #[test]
    fn a_new_tag_replaces_the_tag_or_digest_and_never_the_registry_port() {
        assert_eq!(
            with_tag("reg:5000/team/search:abc1234", "fff0000"),
            "reg:5000/team/search:fff0000"
        );
        assert_eq!(
            with_tag("reg:5000/team/search", "fff0000"),
            "reg:5000/team/search:fff0000"
        );
        assert_eq!(
            with_tag("reg/search@sha256:00", "fff0000"),
            "reg/search:fff0000"
        );
        assert_eq!(with_tag("search", "fff0000"), "search:fff0000");
    }

    /// The API server's rules for keys and label values, which the snapshot now applies too: a real
    /// server refused `harness.dev/claim.device/1` and a forked task's id as a label value.
    #[test]
    fn keys_and_label_values_are_held_to_the_api_server_s_rules() {
        assert!(
            valid_key("harness.dev/claim.device-1")
                && valid_key("app")
                && valid_key("kubernetes.io/metadata.name")
        );
        assert!(
            !valid_key("harness.dev/claim.device/1")
                && !valid_key("harness.dev/")
                && !valid_key("Bad_Prefix.io/x")
        );
        assert!(!valid_key(&format!("harness.dev/{}", "a".repeat(64))));
        assert!(
            valid_name("")
                && valid_name("T-demo-20261225-x")
                && !valid_name("-x")
                && !valid_name(&"a".repeat(64))
        );
        let refused =
            invalid_metadata(&json!({"metadata": {"labels": {TASK_LABEL: "a".repeat(64)}}}))
                .unwrap();
        assert!(refused.contains("Invalid value"), "{refused}");
        assert!(invalid_metadata(
            &json!({"spec": {"template": {"metadata": {"annotations": {"a/b/c": "x"}}}}})
        )
        .is_some());
    }

    #[test]
    fn a_resource_that_cannot_be_in_a_key_is_claimed_under_its_digest() {
        assert_eq!(
            resource_key(CLAIM_PREFIX, "device-1"),
            "harness.dev/claim.device-1"
        );
        let slashed = resource_key(CLAIM_PREFIX, "device/1");
        assert!(
            valid_key(&slashed) && slashed.starts_with("harness.dev/claim.device-1-"),
            "{slashed}"
        );
        assert_ne!(
            slashed,
            resource_key(CLAIM_PREFIX, "device:1"),
            "the digest tells apart what the name part cannot"
        );
        let long = resource_key(FENCE_PREFIX, &"pool ".repeat(30));
        assert!(valid_key(&long), "{long}");
        let (_dir, mut kube, config) = world("claim-key");
        let first = ask(
            &mut kube,
            &config,
            json!({"op": "claim", "instance": "t43", "task": "T-2", "params": {"resource": "device/1"}}),
        );
        assert_eq!(first["claim"]["token"], "1", "{first}");
        let second = ask(
            &mut kube,
            &config,
            json!({"op": "claim", "instance": "t43", "task": "T-3", "params": {"resource": "device/1"}}),
        );
        assert_eq!(second["code"], "held", "{second}");
        assert_eq!(
            ask(
                &mut kube,
                &config,
                json!({"op": "unclaim", "instance": "t43", "token": "1", "params": {"resource": "device/1"}})
            ),
            json!({"ok": true})
        );
    }

    #[test]
    fn a_claim_on_a_namespace_with_no_annotations_makes_the_map_first() {
        let (_dir, mut kube, config) = world("bare");
        // lane-t43 has no annotations, as `kubectl create namespace` leaves it.
        let claimed = ask(
            &mut kube,
            &config,
            json!({"op": "claim", "instance": "t43", "task": "T-2", "params": {"resource": "device-1"}}),
        );
        assert_eq!(claimed["ok"], true, "{claimed}");
        let namespace = kube.get("namespace", None, Some("lane-t43"), None).unwrap();
        assert_eq!(
            namespace["metadata"]["annotations"]["harness.dev/claim.device-1"],
            "T-2 1"
        );
    }

    #[test]
    fn a_task_id_too_long_for_a_label_is_labelled_by_digest_and_named_whole_in_an_annotation() {
        let (_dir, mut kube, config) = world("long-task");
        let task = "T-averyverylongprojec-20261225-implement-the-long-feature-name-F-follow-up-on-the-review";
        assert!(task.len() > 63);
        let before = ask(
            &mut kube,
            &config,
            json!({"op": "identify", "task": task, "keys": ["route.lane"]}),
        );
        assert_eq!(
            before["ok"], true,
            "an id no label can hold finds no lane, it does not fail: {before}"
        );
        let given = ask(
            &mut kube,
            &config,
            json!({"op": "prepare", "instance": "t43", "params": {"key": "route.lane", "value": task}}),
        );
        assert_eq!(given["ok"], true, "{given}");
        let found = ask(
            &mut kube,
            &config,
            json!({"op": "identify", "task": task, "keys": ["route.lane"]}),
        );
        assert_eq!(
            found["facts"]["route.lane"]["value"],
            format!("t43 (task {task})"),
            "{found}"
        );
        let namespace = kube.get("namespace", None, Some("lane-t43"), None).unwrap();
        assert_eq!(
            namespace["metadata"]["labels"][TASK_LABEL],
            task_label(task)
        );
        // Given on to a short id, the annotation goes; compensating restores the long owner, then nobody.
        let again = ask(
            &mut kube,
            &config,
            json!({"op": "prepare", "instance": "t43", "params": {"key": "route.lane", "value": "T-7"}}),
        );
        let namespace = kube.get("namespace", None, Some("lane-t43"), None).unwrap();
        assert!(
            namespace["metadata"]["annotations"]
                .get(TASK_ANNOTATION)
                .is_none(),
            "{namespace}"
        );
        assert_eq!(
            ask(
                &mut kube,
                &config,
                json!({"op": "compensate", "token": again["effects"][0]["id"]})
            ),
            json!({"ok": true})
        );
        let found = ask(
            &mut kube,
            &config,
            json!({"op": "identify", "instance": "t43", "keys": ["route.lane"]}),
        );
        assert_eq!(
            found["facts"]["route.lane"]["value"],
            format!("t43 (task {task})")
        );
        assert_eq!(
            ask(
                &mut kube,
                &config,
                json!({"op": "compensate", "token": given["effects"][0]["id"]})
            ),
            json!({"ok": true})
        );
        let found = ask(
            &mut kube,
            &config,
            json!({"op": "identify", "instance": "t43", "keys": ["route.lane"]}),
        );
        assert_eq!(found["facts"]["route.lane"]["value"], "t43");
    }

    #[test]
    fn an_instance_no_label_can_name_is_not_found_and_an_invalid_object_is_not_retried() {
        let (_dir, mut kube, config) = world("bad-instance");
        let unknown = ask(
            &mut kube,
            &config,
            json!({"op": "identify", "instance": "lane/../x"}),
        );
        assert_eq!(unknown["code"], "not_found", "{unknown}");
        let failure = Failure::from(
            "kubectl patch: The Namespace \"x\" is invalid: metadata.labels: Invalid value: \"y\""
                .to_string(),
        );
        assert_eq!(failure.code, "invalid");
        assert_eq!(
            Failure::from("kubectl get: Unable to connect to the server".to_string()).code,
            "unavailable"
        );
        assert_eq!(
            said(b"The Namespace \"x\" is invalid:\n* metadata.annotations: Invalid value\n"),
            "The Namespace \"x\" is invalid: * metadata.annotations: Invalid value"
        );
    }

    #[test]
    fn an_effect_of_the_one_path_form_is_still_compensated() {
        let (_dir, mut kube, config) = world("legacy-undo");
        let path = "/spec/template/spec/containers/0/image";
        ask(
            &mut kube,
            &config,
            json!({"op": "prepare", "instance": "t42", "params": {"key": "code.search", "value": "fff0000"}}),
        );
        let undo = json!({"kind": "deployment", "namespace": "lane-t42", "name": "search", "path": path, "old": "reg/search:abc1234", "new": "reg/search:fff0000"});
        let id = format!("{UNDO_PREFIX}{}", hex(&undo.to_string()));
        assert_eq!(
            ask(&mut kube, &config, json!({"op": "compensate", "token": id})),
            json!({"ok": true})
        );
        let read = ask(
            &mut kube,
            &config,
            json!({"op": "identify", "instance": "t42", "keys": ["code.search"]}),
        );
        assert_eq!(read["facts"]["code.search"]["value"], "abc1234");
    }

    /// A cluster whose controller takes `lag` reads to observe a new generation, as a real one does.
    struct Lagging {
        inner: Snapshot,
        lag: u32,
        pending: u32,
        reads: u32,
    }

    impl Kube for Lagging {
        fn get(
            &mut self,
            kind: &str,
            namespace: Option<&str>,
            name: Option<&str>,
            selector: Option<&str>,
        ) -> Result<Value, String> {
            let mut found = self.inner.get(kind, namespace, name, selector)?;
            self.reads += 1;
            if self.pending > 0 && kind == "deployment" {
                self.pending -= 1;
                let stale = |object: &mut Value| object["status"]["observedGeneration"] = json!(0);
                match found.get_mut("items").and_then(Value::as_array_mut) {
                    Some(items) => items.iter_mut().for_each(stale),
                    None => stale(&mut found),
                }
            }
            Ok(found)
        }

        fn patch(
            &mut self,
            kind: &str,
            namespace: Option<&str>,
            name: &str,
            ops: &Value,
        ) -> Result<Value, String> {
            self.pending = self.lag;
            self.inner.patch(kind, namespace, name, ops)
        }
    }

    #[test]
    fn prepare_and_compensate_wait_for_the_rollout_within_the_deadline_and_say_when_it_did_not_finish(
    ) {
        let (_dir, kube, config) = world("lagging");
        let mut kube = Lagging {
            inner: kube,
            lag: 2,
            pending: 0,
            reads: 0,
        };
        let request = |value: &str| json!({"v": 1, "op": "prepare", "instance": "t42", "deadline_s": 10, "params": {"key": "code.search", "value": value}});
        let prepared = serve(&request("fff0000"), &config, &mut kube);
        assert_eq!(prepared["ok"], true, "{prepared}");
        assert!(
            !prepared["effects"][0]["what"]
                .as_str()
                .unwrap()
                .contains("rolling out"),
            "{prepared}"
        );
        let read = serve(
            &json!({"v": 1, "op": "identify", "instance": "t42", "keys": ["code.search"]}),
            &config,
            &mut kube,
        );
        assert_eq!(
            read["facts"]["code.search"]["value"], "fff0000",
            "read once the rollout completed: {read}"
        );
        let undone = serve(
            &json!({"v": 1, "op": "compensate", "deadline_s": 10, "token": prepared["effects"][0]["id"]}),
            &config,
            &mut kube,
        );
        assert_eq!(undone, json!({"ok": true}));
        let read = serve(
            &json!({"v": 1, "op": "identify", "instance": "t42", "keys": ["code.search"]}),
            &config,
            &mut kube,
        );
        assert_eq!(read["facts"]["code.search"]["value"], "abc1234", "{read}");
        // A rollout that does not complete in time: the write is still an effect, and says so.
        kube.lag = 1000;
        let stuck = serve(
            &json!({"v": 1, "op": "prepare", "instance": "t42", "deadline_s": 1, "params": {"key": "code.search", "value": "eee0000"}}),
            &config,
            &mut kube,
        );
        assert_eq!(stuck["ok"], true, "{stuck}");
        assert!(
            stuck["effects"][0]["what"]
                .as_str()
                .unwrap()
                .contains("rolling out"),
            "{stuck}"
        );
        let read = serve(
            &json!({"v": 1, "op": "identify", "instance": "t42", "keys": ["code.search"]}),
            &config,
            &mut kube,
        );
        assert!(
            read["facts"]["code.search"]["value"]
                .as_str()
                .unwrap()
                .starts_with("eee0000 (rolling out"),
            "{read}"
        );
    }
}
