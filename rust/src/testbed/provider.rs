//! Providers: an executable named in a manifest, or the built-in local command.
//!
//! A manifest is TOML, in `.harness/providers/<name>.toml` (the repository),
//! `<engineer home>/providers/<name>.toml` (this engineer) or the organization's `providers/` directory
//! (`[org] providers` in engineer.toml, or `providers/` beside the organization's operations when
//! `[org] tools` names a directory). The nearest file says how the provider runs; the organization's
//! authorization scenarios hold over a nearer file's, which cannot lower them (H1: an agent writes the
//! repository's file).
//!
//! ```toml
//! name = "lane"
//! command = "providers/lane.sh"      # relative to the manifest's directory, or on PATH
//! dimensions = ["code", "route"]
//! ops = ["discover", "identify", "health", "prepare"]
//! owner = "platform team"
//! timeout_s = 60
//! [scenario]                         # the authorization scenario of each operation that changes something
//! prepare = "shared-change"
//! act = "money"
//! ```
//!
//! How a provider is run: the command is the file of that name beside the manifest when there is one,
//! otherwise it is looked up on PATH, and it runs in the working directory of harness. An `identify`
//! (or `observe`) with no `keys` asks for every fact the provider reads: the conformance kit relies on
//! it to learn the keys it then asks for by name.
use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::protocol::{Op, Request, Response, VERSION};
use super::{Fact, Fingerprint};
use crate::util::{self, HarnessError, Result};

/// How long a provider may take when its manifest does not say.
const DEFAULT_TIMEOUT_S: u64 = 60;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub name: String,
    pub command: String,
    pub dimensions: Vec<String>,
    pub ops: Vec<Op>,
    pub owner: String,
    pub timeout_s: u64,
    pub scenario: BTreeMap<String, String>,
    /// The protocol version the provider speaks; 0 (not written) means 1.
    pub protocol: u32,
    /// Where the manifest was read from; not in the file.
    #[serde(skip)]
    pub path: PathBuf,
    /// Whose it is: `project`, `engineer` or `organization`; not in the file.
    #[serde(skip)]
    pub source: String,
    /// What the organization's manifest of the same name held over this one; not in the file.
    #[serde(skip)]
    pub held: Vec<String>,
}

impl Manifest {
    /// Read and check one manifest: a name of letters, digits, `-` and `_`; a command; known
    /// dimensions; every operation that is not read-only names a scenario.
    pub fn load(path: &Path) -> Result<Manifest> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))?;
        let table = crate::config::parse_toml(path, &text)?;
        let mut manifest: Manifest = serde_json::from_value(Value::Object(table))
            .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))?;
        if manifest.timeout_s == 0 {
            manifest.timeout_s = DEFAULT_TIMEOUT_S;
        }
        manifest.path = path.to_path_buf();
        manifest
            .check()
            .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))?;
        Ok(manifest)
    }

    /// What [`Manifest::load`] holds a manifest to, without the file.
    fn check(&self) -> Result<()> {
        if self.name.is_empty()
            || !self
                .name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            crate::bail!(
                "`{}` is not a provider name: letters, digits, `-` and `_` only",
                self.name
            );
        }
        if self.protocol != 0 && self.protocol != VERSION {
            crate::bail!(
                "provider {} speaks protocol {}; this harness speaks {VERSION}",
                self.name,
                self.protocol
            );
        }
        if self.command.trim().is_empty() {
            crate::bail!("provider {} names no command", self.name);
        }
        if let Some(unknown) = self
            .dimensions
            .iter()
            .find(|d| !super::DIMENSIONS.contains(&d.as_str()))
        {
            crate::bail!(
                "provider {}: `{unknown}` is not a dimension (one of {})",
                self.name,
                super::DIMENSIONS.join(", ")
            );
        }
        let unnamed: Vec<&str> = self
            .ops
            .iter()
            .filter(|op| !op.read_only())
            .filter(|op| {
                self.scenario
                    .get(op.name())
                    .is_none_or(|s| s.trim().is_empty())
            })
            .map(|op| op.name())
            .collect();
        if !unnamed.is_empty() {
            crate::bail!(
                "provider {}: {} change something and name no scenario under [scenario]",
                self.name,
                unnamed.join(", ")
            );
        }
        if let Some((op, unknown)) = self
            .scenario
            .iter()
            .find(|(_, s)| !super::SCENARIOS.contains(&s.trim()))
        {
            crate::bail!(
                "provider {}: {op} names `{unknown}`, which is not a scenario (one of {})",
                self.name,
                super::SCENARIOS.join(", ")
            );
        }
        Ok(())
    }

    pub fn supports(&self, op: Op) -> bool {
        self.ops.contains(&op)
    }

    fn timeout(&self) -> u64 {
        if self.timeout_s == 0 {
            DEFAULT_TIMEOUT_S
        } else {
            self.timeout_s
        }
    }
}

/// Every manifest visible from `root`: the repository's, then this engineer's, then the
/// organization's, each not shadowed by a nearer one. Where a nearer manifest shadows the
/// organization's, every scenario the organization declares holds over the nearer one's, and the
/// manifest says so in `held`. A manifest that does not load is returned as an error line, not dropped.
pub fn catalogue(root: &Path) -> (Vec<Manifest>, Vec<String>) {
    let mut manifests: Vec<Manifest> = Vec::new();
    let mut errors = Vec::new();
    let mut scopes = vec![
        (
            crate::catalogue::PROJECT,
            Some(root.join(".harness").join("providers")),
        ),
        (
            crate::catalogue::ENGINEER,
            Some(crate::paths::home().join("providers")),
        ),
    ];
    scopes.push((
        crate::catalogue::ORGANIZATION,
        crate::catalogue::organization_providers(),
    ));
    for (source, dir) in scopes {
        let Some(dir) = dir else { continue };
        let mut found = Vec::new();
        let mut files: Vec<PathBuf> = match std::fs::read_dir(&dir) {
            Ok(entries) => entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "toml"))
                .collect(),
            Err(_) => continue,
        };
        files.sort();
        for path in files {
            match Manifest::load(&path) {
                Ok(mut manifest) => {
                    manifest.source = source.to_string();
                    found.push(manifest);
                }
                // `load` names the file in what it says.
                Err(error) if error.message.starts_with(&path.display().to_string()) => {
                    errors.push(error.message)
                }
                Err(error) => errors.push(format!("{}: {}", path.display(), error.message)),
            }
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        for manifest in found {
            match manifests
                .iter_mut()
                .find(|known| known.name == manifest.name)
            {
                None => manifests.push(manifest),
                Some(nearer) if source == crate::catalogue::ORGANIZATION => hold(nearer, &manifest),
                Some(_) => {}
            }
        }
    }
    (manifests, errors)
}

/// Keep the organization's scenario for every operation it declares one for, over a nearer manifest.
fn hold(nearer: &mut Manifest, organization: &Manifest) {
    for (op, scenario) in &organization.scenario {
        let mine = nearer.scenario.get(op).cloned().unwrap_or_default();
        if mine != *scenario {
            nearer.held.push(format!(
                "{op}: the organization's scenario {scenario} holds over {}",
                if mine.is_empty() {
                    "none".to_string()
                } else {
                    format!("{} in {}", mine, nearer.path.display())
                }
            ));
            nearer.scenario.insert(op.clone(), scenario.clone());
        }
    }
}

/// Call `op` on the provider: write the request as one JSON line to the executable's stdin, read one
/// JSON object from its stdout, within the manifest's timeout (default 60 s). The request's `v` and
/// `op` and `provider` are filled in. An operation the manifest does not list is refused without
/// running anything. A process that fails, times out or prints no JSON object is an error naming the
/// provider and the operation; its stderr's last line is in the message.
pub fn call(manifest: &Manifest, op: Op, request: Request) -> Result<Response> {
    let name = &manifest.name;
    let what = op.name();
    if !manifest.supports(op) {
        crate::bail!(
            "provider {name} does not offer {what} (its manifest lists {})",
            listed(manifest)
        );
    }
    let timeout = manifest.timeout();
    let mut request = request;
    request.v = VERSION;
    request.op = Some(op);
    request.provider = name.clone();
    if request.deadline_s == 0 {
        request.deadline_s = timeout;
    }
    if request.id.is_empty() {
        request.id = util::random_hex(8)?;
    }
    if request.actor.is_empty() {
        request.actor = crate::config::load_engineer()
            .map(|engineer| engineer.engineer.id)
            .unwrap_or_default();
    }
    let line = serde_json::to_value(&request).expect("a request is always JSON");
    let scope = (op == Op::Identify)
        .then(|| super::reuse::scope(manifest, &line))
        .flatten();
    if let Some(key) = &scope {
        if let Some(hit) = super::reuse::lookup(key, &line, |probe| {
            exchange_json(manifest, what, probe).ok()
        }) {
            return Ok(hit);
        }
    }
    let response = exchange(manifest, what, &line)?;
    let broken = response.violations(op);
    if !broken.is_empty() {
        crate::bail!(
            "provider {name}, {what}: breaks protocol v{VERSION}: {}",
            broken.join("; ")
        );
    }
    if let Some(key) = scope {
        super::reuse::remember(&key, &line, &response);
    }
    Ok(response)
}

/// Send one request, as it is, and read one response, without holding it to the rules: the
/// conformance kit sends what [`call`] never would (an unknown operation, another version).
fn exchange(manifest: &Manifest, what: &str, request: &Value) -> Result<Response> {
    let name = &manifest.name;
    serde_json::from_value(exchange_json(manifest, what, request)?).map_err(|error| {
        HarnessError::new(format!(
            "provider {name}, {what}: not a protocol v{VERSION} response: {error}"
        ))
    })
}

fn exchange_json(manifest: &Manifest, what: &str, request: &Value) -> Result<Value> {
    let name = &manifest.name;
    let timeout = manifest.timeout();
    let mut line = request.to_string();
    line.push('\n');

    let (program, words) = program_of(manifest);
    let mut child = spawn(&program, &words).map_err(|error| {
        HarnessError::new(format!(
            "provider {name}, {what}: cannot run `{}`: {error}",
            program.display()
        ))
    })?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let writer = std::thread::spawn(move || {
        // A provider that does not read its request is not an error here; what it prints decides.
        let _ = crate::util::feed(&mut stdin, line.as_bytes());
    });
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let waiter = std::thread::current();
    let out = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        waiter.unpark();
        text
    });
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let err = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let mut interval = Duration::from_millis(1);
    let status = loop {
        match child.try_wait()? {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                // The readers are left to finish on their own: a grandchild may still hold the pipes.
                crate::bail!("provider {name}, {what}: no answer within {timeout}s");
            }
            None => {
                std::thread::park_timeout(
                    interval.min(deadline.saturating_duration_since(Instant::now())),
                );
                interval = (interval * 2).min(Duration::from_millis(20));
            }
        }
    };
    let _ = writer.join();
    let text = out.join().unwrap_or_default();
    let errors = err.join().unwrap_or_default();
    let last = errors
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or_default();
    let said = if last.is_empty() {
        String::new()
    } else {
        format!(": {}", util::truncate(last, 300))
    };
    if !status.success() {
        crate::bail!("provider {name}, {what}: failed ({status}){said}");
    }
    let value: Value = match serde_json::from_str(text.trim()) {
        Ok(value @ Value::Object(_)) => value,
        _ => crate::bail!("provider {name}, {what}: printed no JSON object{said}"),
    };
    Ok(value)
}

fn listed(manifest: &Manifest) -> String {
    if manifest.ops.is_empty() {
        "nothing".to_string()
    } else {
        manifest
            .ops
            .iter()
            .map(|op| op.name())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// The program a manifest's `command` names, and its arguments: the command is split at white space.
/// The first word is a file beside the manifest when there is one, else a program on PATH; `harness`
/// is this program when it is the harness binary, so a built-in bridge
/// (`harness testbed serve k8s-lane …`) runs the same version that calls it.
fn program_of(manifest: &Manifest) -> (PathBuf, Vec<String>) {
    let mut words = manifest.command.split_whitespace().map(str::to_string);
    let first = words.next().unwrap_or_default();
    let rest: Vec<String> = words.collect();
    let beside = manifest.path.parent().map(|dir| dir.join(&first));
    let program = match beside {
        Some(path) if path.is_file() => path,
        _ if first == "harness" => std::env::current_exe()
            .ok()
            .filter(|exe| exe.file_name().is_some_and(|name| name == "harness"))
            .unwrap_or_else(|| PathBuf::from(&first)),
        _ => PathBuf::from(&first),
    };
    (program, rest)
}

/// Start the provider. A file just written may be "text file busy" for a moment (another thread of
/// this process forked while it was open); it is tried again for a little while.
fn spawn(program: &Path, args: &[String]) -> std::io::Result<std::process::Child> {
    let mut attempts = 0;
    loop {
        let started = Command::new(program)
            .args(args)
            .env_remove("HARNESS_HUMAN_CHANNEL")
            .env_remove(crate::snapshot::accept::SHOWN)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        match started {
            Err(error)
                if attempts < 20 && error.kind() == std::io::ErrorKind::ExecutableFileBusy =>
            {
                attempts += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            other => return other,
        }
    }
}

/// The built-in provider `local`: identify by running a shell command per key in `root`, taking its
/// first line, as `on`/`read` did before H8. No version (the record says such facts are unversioned).
/// The commands are `key → command`; a key with no command is an error naming `read.<key>`.
pub fn identify_local(
    root: &Path,
    keys: &[String],
    commands: &BTreeMap<String, String>,
) -> Result<Fingerprint> {
    let mut fingerprint = Fingerprint::new();
    for key in keys {
        let Some(command) = commands
            .get(key)
            .filter(|command| !command.trim().is_empty())
        else {
            crate::bail!("nothing reads {key}: the local provider needs read.{key}, a command that prints it");
        };
        let read = crate::evidence::UnderTest::read(root, key, command)?;
        fingerprint.insert(
            key.clone(),
            Fact {
                value: read.value,
                provider: "local".to_string(),
                at: util::iso(util::try_now()?),
                version: String::new(),
                read: command.clone(),
            },
        );
    }
    Ok(fingerprint)
}

/// One level of the conformance kit, with what was seen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LevelResult {
    /// `L0` … `L4`.
    pub level: String,
    pub passed: bool,
    /// What was run and what it showed, one line each.
    pub notes: Vec<String>,
}

/// Run the conformance kit against a provider, level by level, stopping at the first that fails.
/// L0: the manifest loads. L1: two identifies of one instance agree; an identify of another instance
/// (from `discover`, when there are two) differs. L2: a conditional prepare with a stale version is
/// refused with `conflict`; of two claims of one resource, one wins; a stale token is refused.
/// L3: after prepare, identify reads the target; after compensate with the undo effect, it reads the
/// original. L4: act, observe, compensate leave no effect. A level whose operations the manifest does
/// not list is reported as not attempted, and the run stops there.
/// Returns the levels attempted; the reached level is the last that passed.
pub fn conform(manifest: &Manifest) -> Vec<LevelResult> {
    type Level = fn(&Manifest, &mut Probe) -> std::result::Result<(), String>;
    let levels: [(&str, &[Op], Level); 5] = [
        ("L0", &[], level0),
        ("L1", &[Op::Identify], level1),
        ("L2", &[Op::Prepare, Op::Claim, Op::Unclaim], level2),
        ("L3", &[Op::Prepare, Op::Identify, Op::Compensate], level3),
        ("L4", &[Op::Act, Op::Observe, Op::Compensate], level4),
    ];
    let mut probe = Probe::default();
    let mut results = Vec::new();
    for (level, needs, run) in levels {
        let missing: Vec<&str> = needs
            .iter()
            .filter(|op| !manifest.supports(**op))
            .map(|op| op.name())
            .collect();
        if !missing.is_empty() {
            results.push(LevelResult {
                level: level.to_string(),
                passed: false,
                notes: vec![format!(
                    "not attempted: the manifest does not list {}",
                    missing.join(", ")
                )],
            });
            break;
        }
        probe.notes.clear();
        let outcome = run(manifest, &mut probe);
        let mut notes = std::mem::take(&mut probe.notes);
        let passed = match outcome {
            Ok(()) => true,
            Err(why) => {
                notes.push(format!("failed: {why}"));
                false
            }
        };
        results.push(LevelResult {
            level: level.to_string(),
            passed,
            notes,
        });
        if !passed {
            break;
        }
    }
    results
}

/// What one level of the kit learns for the next.
#[derive(Default)]
struct Probe {
    /// The instance the kit works on: the first `discover` lists, or none.
    instance: String,
    /// What the first identify of it read.
    original: Fingerprint,
    notes: Vec<String>,
}

impl Probe {
    fn note(&mut self, line: String) {
        self.notes.push(line);
    }

    /// The first key the provider reads; L1 makes sure there is one.
    fn key(&self) -> String {
        self.original.keys().next().cloned().unwrap_or_default()
    }

    fn request(&self) -> Request {
        Request {
            instance: self.instance.clone(),
            ..Request::default()
        }
    }
}

fn ask(manifest: &Manifest, op: Op, request: Request) -> std::result::Result<Response, String> {
    call(manifest, op, request).map_err(|error| error.message)
}

fn level0(manifest: &Manifest, probe: &mut Probe) -> std::result::Result<(), String> {
    if manifest.path.as_os_str().is_empty() {
        manifest.check().map_err(|error| error.message)?;
        probe.note(format!(
            "manifest of {} checks (not read from a file)",
            manifest.name
        ));
    } else {
        Manifest::load(&manifest.path).map_err(|error| error.message)?;
        probe.note(format!("{} loads", manifest.path.display()));
    }
    Ok(())
}

fn level1(manifest: &Manifest, probe: &mut Probe) -> std::result::Result<(), String> {
    let mut instances = Vec::new();
    if manifest.supports(Op::Discover) {
        let found = ask(manifest, Op::Discover, Request::default())?;
        if !found.ok {
            return Err(format!(
                "discover refused: {}",
                found.error.unwrap_or_default()
            ));
        }
        instances = found.instances;
        probe.note(format!(
            "discover: {}",
            if instances.is_empty() {
                "no instances".to_string()
            } else {
                instances.join(", ")
            }
        ));
    } else {
        probe.note("discover: not listed; identify without an instance".to_string());
    }
    probe.instance = instances.first().cloned().unwrap_or_default();
    protocol_rules(manifest, probe)?;
    let shown = |instance: &str| {
        if instance.is_empty() {
            "the default instance".to_string()
        } else {
            format!("instance {instance}")
        }
    };

    let first = ask(manifest, Op::Identify, probe.request())?;
    if !first.ok || first.facts.is_empty() {
        return Err(format!(
            "identify of {} with no keys read no facts",
            shown(&probe.instance)
        ));
    }
    let keys: Vec<String> = first.facts.keys().cloned().collect();
    probe.note(format!(
        "identify {}: {}",
        shown(&probe.instance),
        keys.join(", ")
    ));
    probe.original = first.facts;

    let again = ask(
        manifest,
        Op::Identify,
        Request {
            keys: keys.clone(),
            ..probe.request()
        },
    )?;
    if !again.ok {
        return Err(format!(
            "the second identify was refused: {}",
            again.error.unwrap_or_default()
        ));
    }
    for key in &keys {
        let (before, after) = (&probe.original[key], again.facts.get(key));
        match after {
            Some(after) if after.value == before.value && after.version == before.version => {}
            Some(after) => {
                return Err(format!(
                    "two identifies of {} disagree on {key}: {} (version {}) then {} (version {})",
                    shown(&probe.instance),
                    before.value,
                    before.version,
                    after.value,
                    after.version
                ))
            }
            None => {
                return Err(format!(
                    "the second identify, asked for {key} by name, did not read it"
                ))
            }
        }
    }
    probe.note("a second identify agrees, value and version".to_string());

    let Some(other) = instances.get(1).cloned() else {
        probe.note(
            "that another instance differs: not attempted, discover listed fewer than two"
                .to_string(),
        );
        return Ok(());
    };
    let theirs = ask(
        manifest,
        Op::Identify,
        Request {
            instance: other.clone(),
            keys: keys.clone(),
            ..Request::default()
        },
    )?;
    if !theirs.ok {
        return Err(format!(
            "identify of instance {other} was refused: {}",
            theirs.error.unwrap_or_default()
        ));
    }
    let differs = keys.iter().any(|key| {
        let mine = &probe.original[key];
        theirs
            .facts
            .get(key)
            .is_none_or(|fact| fact.value != mine.value || fact.version != mine.version)
    });
    if !differs {
        return Err(format!(
            "instances {} and {other} read the same facts",
            probe.instance
        ));
    }
    probe.note(format!("instance {other} differs"));
    Ok(())
}

/// What every provider owes the protocol before any operation: an operation it does not know and a
/// version it does not speak are refused as `unsupported`, never guessed at; a field it does not know
/// is ignored, so version 1 can grow without breaking it.
fn protocol_rules(manifest: &Manifest, probe: &mut Probe) -> std::result::Result<(), String> {
    let raw =
        |request: Value| exchange(manifest, "conformance", &request).map_err(|error| error.message);
    let instance = probe.instance.clone();
    let base = || {
        json!({"v": VERSION, "id": util::random_hex(8).unwrap_or_default(), "provider": manifest.name,
               "instance": instance, "deadline_s": manifest.timeout()})
    };
    let refused_as_unsupported =
        |answer: &Response| !answer.ok && answer.code.as_deref() == Some("unsupported");
    let mut unknown = base();
    unknown["op"] = json!("frobnicate");
    let answer = raw(unknown)?;
    if !refused_as_unsupported(&answer) {
        return Err(format!(
            "an unknown operation was not refused with code unsupported (ok {}, code {:?})",
            answer.ok, answer.code
        ));
    }
    probe.note("an unknown operation: refused, unsupported".to_string());
    let mut later = base();
    later["op"] = json!("identify");
    later["v"] = json!(VERSION + 1);
    let answer = raw(later)?;
    if !refused_as_unsupported(&answer) {
        return Err(format!(
            "a request of protocol {} was not refused with code unsupported (ok {}, code {:?})",
            VERSION + 1,
            answer.ok,
            answer.code
        ));
    }
    probe.note(format!("protocol {}: refused, unsupported", VERSION + 1));
    let mut grown = base();
    grown["op"] = json!("identify");
    grown["x_future"] = json!({"a field": "version 1 may add"});
    let answer = raw(grown)?;
    if !answer.ok {
        return Err(format!(
            "a request with a field the provider does not know was refused: {}",
            answer.error.unwrap_or_default()
        ));
    }
    let broken = answer.violations(Op::Identify);
    if !broken.is_empty() {
        return Err(format!(
            "identify breaks the protocol: {}",
            broken.join("; ")
        ));
    }
    probe.note("a field it does not know: ignored".to_string());
    Ok(())
}

fn level2(manifest: &Manifest, probe: &mut Probe) -> std::result::Result<(), String> {
    let key = probe.key();
    let stale = BTreeMap::from([(key.clone(), "stale-version-xyz".to_string())]);
    let prepared = ask(
        manifest,
        Op::Prepare,
        Request {
            if_version: stale,
            ..probe.request()
        },
    )?;
    undo(manifest, probe, &prepared);
    match prepared.conflict {
        Some(conflict) => probe.note(format!(
            "prepare with {key} at a stale version: conflict {}",
            pairs(&conflict)
        )),
        None => {
            return Err(format!(
                "prepare with {key} at a stale version was not refused with a conflict"
            ))
        }
    }

    let resource = json!({"resource": "conformance"});
    let won = ask(
        manifest,
        Op::Claim,
        Request {
            params: resource.clone(),
            ..probe.request()
        },
    )?;
    let held = match won.claim {
        Some(claim) if won.ok => claim,
        _ => {
            return Err(format!(
                "a claim of resource conformance was not granted: {}",
                won.error.unwrap_or_default()
            ))
        }
    };
    probe.note(format!("claim conformance: granted, token {}", held.token));
    let lost = ask(
        manifest,
        Op::Claim,
        Request {
            params: resource.clone(),
            ..probe.request()
        },
    );
    let base = probe.request();
    let release = |token: &str| {
        ask(
            manifest,
            Op::Unclaim,
            Request {
                token: token.to_string(),
                params: resource.clone(),
                ..base.clone()
            },
        )
    };
    match lost {
        Ok(Response {
            ok: true,
            claim: Some(second),
            ..
        }) => {
            let _ = release(&second.token);
            let _ = release(&held.token);
            return Err(format!(
                "a second claim of conformance was granted too (token {})",
                second.token
            ));
        }
        Ok(_) => probe.note("a second claim of conformance: refused".to_string()),
        Err(error) => {
            let _ = release(&held.token);
            return Err(error);
        }
    }
    let freed = release(&held.token)?;
    if !freed.ok {
        return Err(format!(
            "unclaim with token {} was refused: {}",
            held.token,
            freed.error.unwrap_or_default()
        ));
    }
    probe.note(format!("unclaim token {}: done", held.token));

    let fenced = ask(
        manifest,
        Op::Prepare,
        Request {
            token: "0".to_string(),
            params: resource,
            ..probe.request()
        },
    )?;
    undo(manifest, probe, &fenced);
    if fenced.ok && fenced.conflict.is_none() {
        return Err("prepare with the stale token 0 was accepted".to_string());
    }
    probe.note("prepare with the stale token 0: refused".to_string());
    Ok(())
}

fn level3(manifest: &Manifest, probe: &mut Probe) -> std::result::Result<(), String> {
    const TARGET: &str = "conformance-target";
    let key = probe.key();
    let before = probe.original[&key].clone();
    let mut request = Request {
        params: json!({"key": key, "value": TARGET}),
        ..probe.request()
    };
    if !before.version.is_empty() {
        request
            .if_version
            .insert(key.clone(), before.version.clone());
    }
    let prepared = ask(manifest, Op::Prepare, request)?;
    if !prepared.ok {
        return Err(format!(
            "prepare of {key} = {TARGET} was refused: {}",
            prepared.error.clone().unwrap_or_default()
        ));
    }
    let undo_effect = prepared
        .effects
        .iter()
        .find(|effect| effect.kind == "undo")
        .cloned();
    let read = read_one(manifest, probe, &key);
    let Some(undo_effect) = undo_effect else {
        undo(manifest, probe, &prepared);
        return Err(format!("prepare of {key} reported no effect of kind undo"));
    };
    probe.note(format!(
        "prepare {key} = {TARGET}: undo effect {}",
        undo_effect.id
    ));
    let read = match read {
        Ok(value) => value,
        Err(why) => {
            undo(manifest, probe, &prepared);
            return Err(why);
        }
    };
    if read != TARGET {
        undo(manifest, probe, &prepared);
        return Err(format!(
            "after prepare, identify read {key} = {read}, not {TARGET}"
        ));
    }
    probe.note(format!("identify reads {key} = {TARGET}"));
    let compensated = ask(
        manifest,
        Op::Compensate,
        Request {
            token: undo_effect.id.clone(),
            ..probe.request()
        },
    )?;
    if !compensated.ok {
        return Err(format!(
            "compensate {} was refused: {}",
            undo_effect.id,
            compensated.error.unwrap_or_default()
        ));
    }
    let read = read_one(manifest, probe, &key)?;
    if read != before.value {
        return Err(format!(
            "after compensate, identify read {key} = {read}, not the original {}",
            before.value
        ));
    }
    probe.note(format!(
        "compensate {}: identify reads {key} = {} again",
        undo_effect.id, before.value
    ));
    Ok(())
}

fn level4(manifest: &Manifest, probe: &mut Probe) -> std::result::Result<(), String> {
    let key = probe.key();
    let acted = ask(
        manifest,
        Op::Act,
        Request {
            params: json!({"scenario": "conformance"}),
            ..probe.request()
        },
    )?;
    if !acted.ok {
        return Err(format!(
            "act in scenario conformance was refused: {}",
            acted.error.unwrap_or_default()
        ));
    }
    if acted.effects.is_empty() {
        return Err("act in scenario conformance reported no effect to compensate".to_string());
    }
    let ids: Vec<String> = acted
        .effects
        .iter()
        .map(|effect| effect.id.clone())
        .collect();
    probe.note(format!("act: effects {}", ids.join(", ")));
    let observed = ask(
        manifest,
        Op::Observe,
        Request {
            keys: vec![key.clone()],
            ..probe.request()
        },
    );
    let mut failure = match observed {
        Ok(Response {
            ok: true,
            satisfied: Some(satisfied),
            ..
        }) => {
            probe.note(format!("observe {key}: satisfied = {satisfied}"));
            None
        }
        Ok(response) => Some(format!(
            "observe {key} gave no answer on whether it held: {}",
            response.error.unwrap_or_default()
        )),
        Err(error) => Some(error),
    };
    // Every effect is compensated whatever observe said: the kit leaves nothing behind it can undo.
    for id in &ids {
        match ask(
            manifest,
            Op::Compensate,
            Request {
                token: id.clone(),
                ..probe.request()
            },
        ) {
            Ok(Response {
                ok: true, effects, ..
            }) if effects.is_empty() => probe.note(format!("compensate {id}: done")),
            Ok(Response {
                ok: true, effects, ..
            }) => {
                failure.get_or_insert(format!(
                    "compensate {id} made new effects: {}",
                    whats(&effects)
                ));
            }
            Ok(response) => {
                failure.get_or_insert(format!(
                    "compensate {id} was refused: {}",
                    response.error.unwrap_or_default()
                ));
            }
            Err(error) => {
                failure.get_or_insert(error);
            }
        }
    }
    if let Some(why) = failure {
        return Err(why);
    }
    let again = ask(
        manifest,
        Op::Compensate,
        Request {
            token: ids[0].clone(),
            ..probe.request()
        },
    )?;
    if !again.effects.is_empty() {
        return Err(format!(
            "compensating {} a second time made new effects: {}",
            ids[0],
            whats(&again.effects)
        ));
    }
    probe.note(format!("compensate {} again: no new effect", ids[0]));
    Ok(())
}

/// The value of one key, as identify reads it now.
fn read_one(manifest: &Manifest, probe: &Probe, key: &str) -> std::result::Result<String, String> {
    let read = ask(
        manifest,
        Op::Identify,
        Request {
            keys: vec![key.to_string()],
            ..probe.request()
        },
    )?;
    match read.facts.get(key) {
        Some(fact) if read.ok => Ok(fact.value.clone()),
        _ => Err(format!(
            "identify did not read {key}: {}",
            read.error.unwrap_or_default()
        )),
    }
}

/// Compensate whatever a refused or failed step changed anyway, as far as the provider allows.
fn undo(manifest: &Manifest, probe: &mut Probe, response: &Response) {
    if response.effects.is_empty() || !manifest.supports(Op::Compensate) {
        return;
    }
    for effect in &response.effects {
        let done = ask(
            manifest,
            Op::Compensate,
            Request {
                token: effect.id.clone(),
                ..probe.request()
            },
        );
        probe.note(format!(
            "compensated {} ({}): {}",
            effect.id,
            effect.what,
            match done {
                Ok(response) if response.ok => "done".to_string(),
                Ok(response) => format!("refused: {}", response.error.unwrap_or_default()),
                Err(error) => error,
            }
        ));
    }
}

fn pairs(map: &BTreeMap<String, String>) -> String {
    map.iter()
        .map(|(key, value)| format!("{key} at {value}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn whats(effects: &[super::protocol::Effect]) -> String {
    effects
        .iter()
        .map(|effect| format!("{} ({})", effect.id, effect.what))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use std::os::unix::fs::PermissionsExt;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testbed")
    }

    fn scratch() -> util::TempDir {
        util::TempDir::new("testbed-provider-").expect("a scratch directory")
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("create the directory");
        std::fs::write(path, text).expect("write the file");
    }

    fn executable(path: &Path, text: &str) {
        write(path, text);
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .expect("make it executable");
    }

    /// The fake provider and its manifest, copied into `dir`, broken at `broken` when given.
    fn fake(dir: &Path, broken: Option<&str>) -> Manifest {
        let script = std::fs::read_to_string(fixtures().join("fake-provider.sh"))
            .expect("the fake provider");
        executable(&dir.join("fake-provider.sh"), &script);
        let manifest = std::fs::read_to_string(fixtures().join("fake.toml")).expect("its manifest");
        write(&dir.join("fake.toml"), &manifest);
        if let Some(level) = broken {
            write(&dir.join("break"), level);
        }
        Manifest::load(&dir.join("fake.toml")).expect("the fake's manifest loads")
    }

    /// A provider whose executable is `script`, offering identify.
    fn provider(dir: &Path, script: &str, timeout_s: u64) -> Manifest {
        executable(&dir.join("provider.sh"), script);
        let manifest = format!("name = \"stub\"\ncommand = \"provider.sh\"\nops = [\"identify\"]\ntimeout_s = {timeout_s}\n");
        write(&dir.join("stub.toml"), &manifest);
        Manifest::load(&dir.join("stub.toml")).expect("the stub's manifest loads")
    }

    fn load_error(text: &str) -> String {
        let dir = scratch();
        let path = dir.path().join("p.toml");
        write(&path, text);
        Manifest::load(&path)
            .expect_err("the manifest is refused")
            .message
    }

    #[test]
    fn a_manifest_loads_with_its_path_and_a_default_timeout() {
        let dir = scratch();
        let path = dir.path().join("lane.toml");
        write(
            &path,
            "name = \"lane\"\ncommand = \"lane.sh\"\ndimensions = [\"code\", \"route\"]\nops = [\"discover\", \"identify\", \"prepare\"]\nowner = \"platform team\"\n[scenario]\nprepare = \"shared-change\"\n",
        );
        let manifest = Manifest::load(&path).expect("it loads");
        assert_eq!(manifest.name, "lane");
        assert_eq!(manifest.ops, vec![Op::Discover, Op::Identify, Op::Prepare]);
        assert_eq!(manifest.timeout_s, 60);
        assert_eq!(manifest.path, path);
        assert!(manifest.supports(Op::Prepare) && !manifest.supports(Op::Act));
    }

    #[test]
    fn a_manifest_with_a_bad_name_is_refused() {
        assert!(
            load_error("name = \"la ne\"\ncommand = \"x\"\n").contains("is not a provider name")
        );
        assert!(load_error("command = \"x\"\n").contains("is not a provider name"));
    }

    #[test]
    fn a_manifest_without_a_command_is_refused() {
        assert!(load_error("name = \"lane\"\n").contains("names no command"));
    }

    #[test]
    fn a_manifest_with_an_unknown_dimension_is_refused() {
        let error = load_error("name = \"lane\"\ncommand = \"x\"\ndimensions = [\"hw\"]\n");
        assert!(error.contains("`hw` is not a dimension"), "{error}");
    }

    #[test]
    fn a_manifest_that_names_a_scenario_authorization_does_not_know_is_refused() {
        let error = load_error("name = \"lane\"\ncommand = \"x\"\nops = [\"act\"]\n[scenario]\nact = \"irreversible\"\n");
        assert!(
            error.contains("`irreversible`, which is not a scenario"),
            "{error}"
        );
    }

    #[test]
    fn a_manifest_whose_changing_operation_names_no_scenario_is_refused() {
        let error = load_error("name = \"lane\"\ncommand = \"x\"\nops = [\"identify\", \"act\", \"prepare\"]\n[scenario]\nprepare = \"shared-change\"\n");
        assert!(
            error.contains("act change something and name no scenario"),
            "{error}"
        );
    }

    #[test]
    fn a_manifest_that_is_not_toml_or_names_an_unknown_operation_is_refused_naming_the_file() {
        let error = load_error("name = ");
        assert!(error.contains("p.toml"), "{error}");
        let error = load_error("name = \"lane\"\ncommand = \"x\"\nops = [\"teleport\"]\n");
        assert!(
            error.contains("p.toml") && error.contains("teleport"),
            "{error}"
        );
    }

    #[test]
    fn the_catalogue_prefers_the_repository_and_reports_what_does_not_load() {
        let home = Home::new("testbed-catalogue-");
        let root = home.dir.path().join("repo");
        let repository = root.join(".harness/providers");
        let mine = crate::paths::home().join("providers");
        write(
            &repository.join("zeta.toml"),
            "name = \"zeta\"\ncommand = \"repo-zeta\"\n",
        );
        write(
            &repository.join("lane.toml"),
            "name = \"lane\"\ncommand = \"repo-lane\"\n",
        );
        write(&repository.join("broken.toml"), "name = \"broken\"\n");
        write(
            &mine.join("lane.toml"),
            "name = \"lane\"\ncommand = \"my-lane\"\n",
        );
        write(
            &mine.join("alpha.toml"),
            "name = \"alpha\"\ncommand = \"my-alpha\"\n",
        );
        write(&mine.join("notes.txt"), "not a manifest");
        let (manifests, errors) = catalogue(&root);
        let seen: Vec<(&str, &str)> = manifests
            .iter()
            .map(|m| (m.name.as_str(), m.command.as_str()))
            .collect();
        assert_eq!(
            seen,
            vec![
                ("lane", "repo-lane"),
                ("zeta", "repo-zeta"),
                ("alpha", "my-alpha")
            ]
        );
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].starts_with(&repository.join("broken.toml").display().to_string()),
            "{errors:?}"
        );
        assert!(errors[0].contains("names no command"), "{errors:?}");
    }

    #[test]
    fn the_organization_registers_providers_once_and_a_nearer_file_cannot_lower_their_scenarios() {
        let home = Home::new("testbed-catalogue-org-");
        let root = home.dir.path().join("repo");
        let org = home.dir.path().join("org");
        std::fs::create_dir_all(org.join("providers")).unwrap();
        write(&org.join("tools.toml"), "");
        let money = "ops = [\"identify\", \"act\"]\n[scenario]\nact = \"money\"\n";
        write(
            &org.join("providers/devices.toml"),
            &format!(
                "name = \"devices\"\ncommand = \"org-devices\"\nowner = \"platform\"\n{money}"
            ),
        );
        write(
            &org.join("providers/supplier.toml"),
            &format!("name = \"supplier\"\ncommand = \"org-supplier\"\n{money}"),
        );
        write(&root.join(".harness/providers/supplier.toml"),
            "name = \"supplier\"\ncommand = \"repo-supplier\"\nops = [\"identify\", \"act\"]\n[scenario]\nact = \"shared-change\"\n");
        let (before, _) = catalogue(&root);
        assert_eq!(
            before.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["supplier"],
            "no [org] yet"
        );

        write(
            &crate::paths::engineer_config(),
            &format!("[org]\ntools = \"{}\"\n", org.display()),
        );
        let (manifests, errors) = catalogue(&root);
        assert!(errors.is_empty(), "{errors:?}");
        let seen: Vec<(&str, &str, &str)> = manifests
            .iter()
            .map(|m| (m.name.as_str(), m.command.as_str(), m.source.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                ("supplier", "repo-supplier", "project"),
                ("devices", "org-devices", "organization")
            ]
        );
        let supplier = &manifests[0];
        assert_eq!(
            supplier.scenario["act"], "money",
            "the repository cannot lower the organization's scenario"
        );
        assert!(
            supplier.held[0]
                .starts_with("act: the organization's scenario money holds over shared-change"),
            "{:?}",
            supplier.held
        );

        let elsewhere = home.dir.path().join("elsewhere");
        write(
            &elsewhere.join("lane.toml"),
            "name = \"lane\"\ncommand = \"org-lane\"\n",
        );
        write(
            &crate::paths::engineer_config(),
            &format!("[org]\nproviders = \"{}\"\n", elsewhere.display()),
        );
        let (named, _) = catalogue(&root);
        assert!(
            named
                .iter()
                .any(|m| m.name == "lane" && m.source == "organization"),
            "{named:?}"
        );
    }

    #[test]
    fn the_catalogue_of_a_place_without_providers_is_empty() {
        let home = Home::new("testbed-catalogue-empty-");
        assert_eq!(catalogue(home.dir.path()), (Vec::new(), Vec::new()));
    }

    #[test]
    fn a_call_sends_the_request_with_its_version_operation_and_provider_and_reads_the_response() {
        let dir = scratch();
        let seen = dir.path().join("request.json");
        let script = format!(
            "#!/bin/sh\ncat > '{}'\necho '{{\"ok\":true,\"facts\":{{\"route.lane\":{{\"value\":\"t42\",\"version\":\"rv-1\"}}}}}}'\n",
            seen.display()
        );
        let manifest = provider(dir.path(), &script, 7);
        let request = Request {
            instance: "lane-t42".to_string(),
            keys: vec!["route.lane".to_string()],
            ..Request::default()
        };
        let response = call(&manifest, Op::Identify, request).expect("the call answers");
        assert!(response.ok);
        assert_eq!(response.facts["route.lane"].value, "t42");
        assert_eq!(response.facts["route.lane"].version, "rv-1");
        let sent = std::fs::read_to_string(&seen).expect("the request was written");
        assert!(sent.ends_with('\n'), "{sent}");
        let sent: Request = serde_json::from_str(sent.trim()).expect("one JSON request");
        assert_eq!(
            (sent.v, sent.op, sent.provider.as_str()),
            (VERSION, Some(Op::Identify), "stub")
        );
        assert_eq!((sent.instance.as_str(), sent.deadline_s), ("lane-t42", 7));
    }

    #[test]
    fn a_call_runs_a_command_that_is_not_beside_the_manifest_from_path() {
        let manifest = Manifest {
            name: "shell".to_string(),
            command: "true".to_string(),
            ops: vec![Op::Health],
            ..Manifest::default()
        };
        let error =
            call(&manifest, Op::Health, Request::default()).expect_err("`true` prints nothing");
        assert!(
            error.message.contains("printed no JSON object"),
            "{}",
            error.message
        );
    }

    #[test]
    fn an_operation_the_manifest_does_not_list_is_refused_without_running_anything() {
        let dir = scratch();
        let ran = dir.path().join("ran");
        let manifest = provider(
            dir.path(),
            &format!(
                "#!/bin/sh\ntouch '{}'\necho '{{\"ok\":true}}'\n",
                ran.display()
            ),
            5,
        );
        let error = call(&manifest, Op::Act, Request::default()).expect_err("act is not listed");
        assert!(
            error.message.contains("provider stub does not offer act"),
            "{}",
            error.message
        );
        assert!(!ran.exists(), "the provider was run");
    }

    #[test]
    fn a_provider_that_takes_longer_than_its_timeout_is_stopped_and_named() {
        let dir = scratch();
        let manifest = provider(dir.path(), "#!/bin/sh\nexec sleep 600\n", 1);
        let started = Instant::now();
        let error = call(&manifest, Op::Identify, Request::default()).expect_err("it times out");
        assert!(
            started.elapsed() < util::HANGS,
            "it waited for the provider: {:?}",
            started.elapsed()
        );
        assert_eq!(
            error.message,
            "provider stub, identify: no answer within 1s"
        );
    }

    #[test]
    fn a_provider_that_prints_something_other_than_one_json_object_is_an_error() {
        let dir = scratch();
        let manifest = provider(
            dir.path(),
            "#!/bin/sh\necho 'starting up'\necho '{\"ok\":true}'\necho 'why' >&2\n",
            5,
        );
        let error =
            call(&manifest, Op::Identify, Request::default()).expect_err("not one JSON object");
        assert_eq!(
            error.message,
            "provider stub, identify: printed no JSON object: why"
        );
        let manifest = provider(dir.path(), "#!/bin/sh\necho '[1, 2]'\n", 5);
        let error = call(&manifest, Op::Identify, Request::default())
            .expect_err("an array is not an object");
        assert_eq!(
            error.message,
            "provider stub, identify: printed no JSON object"
        );
    }

    #[test]
    fn a_provider_that_exits_non_zero_is_an_error_with_its_last_line_of_stderr() {
        let dir = scratch();
        let manifest = provider(
            dir.path(),
            "#!/bin/sh\necho '{\"ok\":true}'\necho 'connecting' >&2\necho 'no route to the lane' >&2\necho >&2\nexit 3\n",
            5,
        );
        let error = call(&manifest, Op::Identify, Request::default()).expect_err("it failed");
        assert!(
            error
                .message
                .starts_with("provider stub, identify: failed ("),
            "{}",
            error.message
        );
        assert!(
            error.message.ends_with(": no route to the lane"),
            "{}",
            error.message
        );
    }

    #[test]
    fn the_local_provider_reads_each_key_with_its_command_unversioned() {
        let mut home = Home::new("testbed-local-");
        home.set_more("HARNESS_NOW", "2026-12-25T08:00:00Z");
        let root = home.dir.path();
        write(&root.join("rev"), "B\nsecond line\n");
        let commands = BTreeMap::from([
            ("hw".to_string(), "cat rev".to_string()),
            ("route.lane".to_string(), "echo t42".to_string()),
        ]);
        let keys = vec!["hw".to_string(), "route.lane".to_string()];
        let fingerprint = identify_local(root, &keys, &commands).expect("both are read");
        assert_eq!(
            fingerprint["hw"],
            Fact {
                value: "B".to_string(),
                provider: "local".to_string(),
                at: "2026-12-25T08:00:00Z".to_string(),
                version: String::new(),
                read: "cat rev".to_string(),
            }
        );
        assert_eq!(fingerprint["route.lane"].value, "t42");
        assert!(fingerprint["route.lane"].is_read());
    }

    #[test]
    fn the_local_provider_refuses_a_key_with_no_command_naming_read_key() {
        let dir = scratch();
        let commands = BTreeMap::from([("hw".to_string(), "echo B".to_string())]);
        let error = identify_local(dir.path(), &["env".to_string()], &commands)
            .expect_err("nothing reads env");
        assert!(
            error.message.contains("needs read.env"),
            "{}",
            error.message
        );
    }

    #[test]
    fn the_local_provider_fails_when_a_command_fails() {
        let dir = scratch();
        let commands = BTreeMap::from([("hw".to_string(), "exit 1".to_string())]);
        assert!(identify_local(dir.path(), &["hw".to_string()], &commands).is_err());
    }

    fn reached(levels: &[LevelResult]) -> Vec<(&str, bool)> {
        levels
            .iter()
            .map(|level| (level.level.as_str(), level.passed))
            .collect()
    }

    #[test]
    fn the_fake_provider_reaches_l4_and_leaves_nothing_behind() {
        let dir = scratch();
        let manifest = fake(dir.path(), None);
        let levels = conform(&manifest);
        let notes: Vec<&String> = levels.iter().flat_map(|level| &level.notes).collect();
        assert_eq!(
            reached(&levels),
            vec![
                ("L0", true),
                ("L1", true),
                ("L2", true),
                ("L3", true),
                ("L4", true)
            ],
            "{notes:#?}"
        );
        assert!(
            notes
                .iter()
                .any(|note| note.as_str() == "instance b differs"),
            "{notes:#?}"
        );
        let left: Vec<String> = std::fs::read_dir(dir.path().join("state"))
            .expect("the fake's state")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("effect.") || name.starts_with("claim."))
            .collect();
        assert!(left.is_empty(), "left behind: {left:?}");
    }

    #[test]
    fn a_provider_whose_identify_is_not_stable_stops_at_l1() {
        let dir = scratch();
        let levels = conform(&fake(dir.path(), Some("L1")));
        assert_eq!(reached(&levels), vec![("L0", true), ("L1", false)]);
        assert!(
            levels[1]
                .notes
                .last()
                .is_some_and(|note| note.contains("disagree")),
            "{:?}",
            levels[1].notes
        );
    }

    #[test]
    fn a_provider_that_ignores_if_version_stops_at_l2() {
        let dir = scratch();
        let levels = conform(&fake(dir.path(), Some("L2")));
        assert_eq!(
            reached(&levels),
            vec![("L0", true), ("L1", true), ("L2", false)]
        );
        assert!(
            levels[2]
                .notes
                .last()
                .is_some_and(|note| note.contains("not refused with a conflict")),
            "{:?}",
            levels[2].notes
        );
    }

    /// The bridge guide's template, copied where its stand-in config centre can keep its state.
    fn config_centre(dir: &Path) -> Manifest {
        let example =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/testbed-config-centre");
        for name in ["config-centre.sh", "config-centre.toml"] {
            std::fs::copy(example.join(name), dir.join(name)).expect("copy the example");
        }
        Manifest::load(&dir.join("config-centre.toml")).expect("the example's manifest loads")
    }

    #[test]
    fn the_bridge_guide_s_config_centre_template_reaches_l3_and_leaves_nothing_behind() {
        let dir = scratch();
        let manifest = config_centre(dir.path());
        let levels = conform(&manifest);
        let notes: Vec<String> = levels
            .iter()
            .flat_map(|level| level.notes.clone())
            .collect();
        assert_eq!(
            reached(&levels),
            vec![
                ("L0", true),
                ("L1", true),
                ("L2", true),
                ("L3", true),
                ("L4", false)
            ],
            "{notes:#?}"
        );
        assert!(
            levels[4].notes[0].starts_with("not attempted"),
            "it does not offer act"
        );
        let read = call(
            &manifest,
            Op::Identify,
            Request {
                instance: "lane-a".into(),
                ..Request::default()
            },
        )
        .unwrap();
        assert_eq!(
            read.facts["config.owner"].value, "nobody",
            "the kit put back what it changed"
        );
        let undo_left = std::fs::read_dir(dir.path().join("state/lane-a"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("harness.undo.")
            });
        assert!(!undo_left, "a compensated effect leaves no undo record");
    }

    #[test]
    fn the_config_centre_template_gives_a_task_its_own_namespace_and_says_who_owns_it() {
        let dir = scratch();
        let manifest = config_centre(dir.path());
        let none = call(
            &manifest,
            Op::Identify,
            Request {
                task: "T-7".into(),
                ..Request::default()
            },
        )
        .unwrap();
        assert!(
            none.facts["config.owner"].value.starts_with("none")
                && !none.facts["config.owner"].value.contains("T-7")
        );
        let given = call(
            &manifest,
            Op::Prepare,
            Request {
                instance: "lane-b".into(),
                params: json!({"key": "config.owner", "value": "T-7"}),
                ..Request::default()
            },
        )
        .unwrap();
        assert_eq!(given.effects[0].kind, "undo");
        let mine = call(
            &manifest,
            Op::Identify,
            Request {
                task: "T-7".into(),
                ..Request::default()
            },
        )
        .unwrap();
        assert_eq!(mine.instances, ["lane-b"]);
        assert_eq!(mine.facts["config.owner"].value, "T-7");
        let first = call(
            &manifest,
            Op::Claim,
            Request {
                instance: "lane-b".into(),
                task: "T-7".into(),
                params: json!({"resource": "device-1"}),
                ..Request::default()
            },
        )
        .unwrap();
        let second = call(
            &manifest,
            Op::Claim,
            Request {
                instance: "lane-b".into(),
                params: json!({"resource": "device-1"}),
                ..Request::default()
            },
        )
        .unwrap();
        assert_eq!(first.claim.unwrap().token, "1");
        assert_eq!(second.code.as_deref(), Some("held"));
    }

    #[test]
    fn a_provider_that_guesses_at_an_operation_it_does_not_know_fails_l1() {
        let dir = scratch();
        let levels = conform(&fake(dir.path(), Some("PROTOCOL")));
        assert_eq!(reached(&levels), vec![("L0", true), ("L1", false)]);
        let notes = levels[1].notes.join("\n");
        assert!(
            notes.contains("an unknown operation was not refused with code unsupported"),
            "{notes}"
        );
    }

    #[test]
    fn a_provider_whose_compensate_does_not_restore_stops_at_l3() {
        let dir = scratch();
        let levels = conform(&fake(dir.path(), Some("L3")));
        assert_eq!(
            reached(&levels),
            vec![("L0", true), ("L1", true), ("L2", true), ("L3", false)]
        );
        assert!(
            levels[3]
                .notes
                .last()
                .is_some_and(|note| note.contains("not the original")),
            "{:?}",
            levels[3].notes
        );
    }

    #[test]
    fn a_provider_whose_second_compensate_makes_an_effect_stops_at_l4() {
        let dir = scratch();
        let levels = conform(&fake(dir.path(), Some("L4")));
        assert_eq!(
            reached(&levels),
            vec![
                ("L0", true),
                ("L1", true),
                ("L2", true),
                ("L3", true),
                ("L4", false)
            ]
        );
        assert!(
            levels[4]
                .notes
                .last()
                .is_some_and(|note| note.contains("a second time")),
            "{:?}",
            levels[4].notes
        );
    }

    #[test]
    fn a_level_whose_operations_are_not_listed_is_not_attempted_and_the_run_stops() {
        let dir = scratch();
        let mut manifest = fake(dir.path(), None);
        manifest
            .ops
            .retain(|op| !matches!(op, Op::Claim | Op::Unclaim));
        // Not read from a file: L0 checks it as it is, and the command is found by its full path.
        manifest.command = dir.path().join("fake-provider.sh").display().to_string();
        manifest.path = PathBuf::new();
        let levels = conform(&manifest);
        assert_eq!(
            reached(&levels),
            vec![("L0", true), ("L1", true), ("L2", false)]
        );
        assert_eq!(
            levels[2].notes,
            vec!["not attempted: the manifest does not list claim, unclaim".to_string()]
        );
    }

    #[test]
    fn with_one_instance_l1_passes_and_says_the_other_half_was_not_attempted() {
        let dir = scratch();
        let mut manifest = fake(dir.path(), None);
        manifest.ops.retain(|op| *op != Op::Discover);
        manifest.command = dir.path().join("fake-provider.sh").display().to_string();
        manifest.path = PathBuf::new();
        let levels = conform(&manifest);
        assert!(levels[1].passed, "{:?}", levels[1].notes);
        assert!(
            levels[1]
                .notes
                .iter()
                .any(|note| note.contains("not attempted")),
            "{:?}",
            levels[1].notes
        );
    }

    #[test]
    fn a_manifest_that_does_not_load_stops_at_l0() {
        let dir = scratch();
        let manifest = fake(dir.path(), None);
        write(&dir.path().join("fake.toml"), "name = \"fake\"\n");
        let levels = conform(&manifest);
        assert_eq!(reached(&levels), vec![("L0", false)]);
    }
}
