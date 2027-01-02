//! Verification evidence: every check that counts is run through here and kept.
//!
//! [`run_recorded`] executes a command and persists its full output, exit code,
//! duration and the git state it ran on under
//! `<engineer home>/evidence/<project>/<day>/<id>/`. A claim then cites an id
//! instead of a memory. Evidence is kept at least 100 days (`[retention]`).
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config;
use crate::journal;
use crate::paths::{self, Project};
use crate::stop;
use crate::util::{self, HarnessError, Result};

pub const TAIL_LINES_FAIL: usize = 40;
pub const TAIL_LINES_PASS: usize = 6;

/// How far back [`tail`] reads: logs are read at the end, never whole.
const TAIL_WINDOW_BYTES: u64 = 64 * 1024;
/// Above this a `keep_file` fallback copy is refused; a hard link is what usually happens.
pub(crate) const KEEP_COPY_LIMIT: u64 = 64 * 1024 * 1024;
/// Named artifacts: one file (or tree) over this is listed in `artifacts_not_kept`, never dropped.
pub const ARTIFACT_FILE_LIMIT: u64 = 64 * 1024 * 1024;
/// Named or declared artifacts: all kept artifacts of one run together over this are listed in `artifacts_not_kept`.
pub const ARTIFACT_RUN_LIMIT: u64 = 256 * 1024 * 1024;
/// How many directories or files a declared-artifact scan looks at before it stops.
const DECLARED_SCAN_LIMIT: usize = 200_000;

thread_local! {
    static ECHO: std::cell::RefCell<Option<Box<dyn FnMut(&[u8])>>> =
        const { std::cell::RefCell::new(None) };
}

/// Write what a streamed command wrote where the person sees it: the terminal, or whatever a
/// test put in its place.
fn echo(chunk: &[u8]) {
    let mut written = false;
    ECHO.with(|sink| {
        if let Some(sink) = sink.borrow_mut().as_mut() {
            sink(chunk);
            written = true;
        }
    });
    if !written {
        let mut stdout = io::stdout();
        let _ = stdout.write_all(chunk);
        let _ = stdout.flush();
    }
}

/// What streamed commands wrote while [`capture_stream`] held the terminal's place.
#[derive(Clone, Default)]
pub struct Streamed(std::rc::Rc<std::cell::RefCell<Vec<u8>>>);

impl Streamed {
    /// What was streamed, as text.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.borrow()).into_owned()
    }
}

/// From here on a streamed command writes into the returned [`Streamed`] instead of the terminal,
/// until the guard is dropped.
pub fn capture_stream() -> (Streamed, impl Drop) {
    let kept = Streamed::default();
    let writer = kept.clone();
    ECHO.with(|sink| {
        *sink.borrow_mut() = Some(Box::new(move |chunk: &[u8]| {
            writer.0.borrow_mut().extend_from_slice(chunk);
        }));
    });
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            ECHO.with(|sink| {
                *sink.borrow_mut() = None;
            });
        }
    }
    (kept, Restore)
}

/// What [`run_recorded`] runs: one line the shell parses, or a program with its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandSpec {
    /// A shell string, run as `sh -c`.
    Shell(String),
    /// An argv, run directly; recorded shell-quoted.
    Args(Vec<String>),
    /// The argv of an agent tool: it starts without what belongs to the session around it ([`crate::front`]).
    Client(Vec<String>),
}

/// One recorded run: what ran, where, on what commit, and how it ended.
///
/// The fields are the keys of `meta.json`, in the order it stores them. `path`
/// and `tail` are absent from the file: they are added to the value
/// [`run_recorded`] returns (and [`load`] sets `path`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Evidence {
    pub id: String,
    pub label: String,
    pub task: String,
    /// The reviewed task plan at launch. Absent for ordinary tasks and drafts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_key: Option<String>,
    pub command: String,
    pub cwd: String,
    pub started: String,
    pub duration_s: f64,
    pub exit_code: i32,
    pub timed_out: bool,
    /// The command is a pipeline, so `exit_code` is its last stage's status and not the command's
    /// answer: `sh -c 'exit 7 | tail'` ends 0 by POSIX rule, and the run was sealed as a pass
    /// (#472). Absent from a record that is not one, so ordinary runs and older records read as
    /// before.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pipeline: bool,
    /// Every command the run's `command` carries inside it, as argv word lists in the order they
    /// were written — what a shell line, a script, a make target or a package script it names runs
    /// (#458). Two runs whose outer `command`, commit and tree agree can differ only here, in a
    /// flag such as `cargo test -q`; keeping the words lets a reader tell them apart. Absent from a
    /// run that carries nothing inside (a single program) and from older records, which read as before.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub argv: Vec<Vec<String>>,
    pub head: String,
    pub branch: String,
    /// Whether git saw changes; `None` when git could not look (never "clean").
    pub dirty: Option<bool>,
    pub engineer: String,
    pub platform: String,
    pub artifacts: Vec<String>,
    /// The LayerFS Commit the run is about, where it ran and the contract in force: see
    /// [`crate::layerfs::Subject::record`]. Absent for every other run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layerfs: Option<Value>,
    /// Artifacts that were named or declared and could not be kept, and why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub artifacts_not_kept: Vec<NotKept>,
    /// What the run was about beyond the commit — a device, firmware, environment or interface
    /// version — by name (#236). Absent in a run that named none, so older records read as before.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub under_test: BTreeMap<String, UnderTest>,
    /// A run on a verifiable environment (H8): the spec, the fingerprint, the validation, the windows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub testbed: Option<crate::testbed::Record>,
    /// The record has a line of digests in the store's chain ([`crate::seal`]); absent in a record made
    /// before there were any.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sealed: bool,
    /// The record arrived in a task bundle that did not carry its raw output (`harness task export`
    /// leaves logs out unless `--with-logs`). The command, exit code, commit and the log's digest
    /// and byte count are here; `output.log` is not, so the record cannot be called verified.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_omitted: Option<LogOmitted>,
    /// Set on the returned record only: the directory holding `output.log`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Set on the returned record only: what is unknown when a change on another machine lost its connection.
    #[serde(skip)]
    pub unknown: Option<String>,
    /// Set on the returned record only: the last lines of the output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tail: Option<String>,
}

/// One value of what a run was about, and who gave it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnderTest {
    pub value: String,
    /// `read`: printed by [`UnderTest::read`] just before the run; `declared`: stated by whoever ran
    /// it, and checked by nobody.
    pub source: String,
    /// The command that printed it, for a value that was read.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub read: String,
}

/// How long a command that reads what a run is about may take.
const READ_SECONDS: u64 = 60;

impl UnderTest {
    pub fn declared(value: &str) -> Self {
        Self {
            value: value.to_string(),
            source: "declared".to_string(),
            read: String::new(),
        }
    }

    /// Run `command` in `root` and take the first line it prints as the value. A command that fails,
    /// prints nothing or takes longer than a minute gives no value: the run is not made.
    pub fn read(root: &Path, key: &str, command: &str) -> Result<Self> {
        use std::io::Read as _;
        let mut child = std::process::Command::new("sh")
            .arg("-c")
            .arg(command)
            .current_dir(root)
            .env_remove("HARNESS_HUMAN_CHANNEL")
            .env_remove(crate::snapshot::accept::SHOWN)
            .stdin(util::null())
            .stdout(std::process::Stdio::piped())
            .stderr(util::null())
            .spawn()
            .map_err(|error| {
                HarnessError::new(format!("cannot read {key} with `{command}`: {error}"))
            })?;
        let mut stdout = child.stdout.take().expect("stdout is piped");
        let reader = std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stdout.read_to_string(&mut text);
            text
        });
        let deadline = Instant::now() + Duration::from_secs(READ_SECONDS);
        let status = loop {
            match child.try_wait()? {
                Some(status) => break status,
                None if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    crate::bail!("cannot read {key}: `{command}` took longer than {READ_SECONDS}s");
                }
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        let text = reader.join().unwrap_or_default();
        if !status.success() {
            crate::bail!("cannot read {key}: `{command}` failed ({status})");
        }
        let value = text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default();
        if value.is_empty() {
            crate::bail!("cannot read {key}: `{command}` printed nothing");
        }
        Ok(Self {
            value: util::truncate(value, 200),
            source: "read".to_string(),
            read: command.to_string(),
        })
    }

    /// `hw=B (read by `cat rev`)`, `env=staging (declared, not read)`.
    pub fn describe(&self, key: &str) -> String {
        if self.source == "read" {
            format!("{key}={} (read by `{}`)", self.value, self.read)
        } else {
            format!("{key}={} (declared, not read)", self.value)
        }
    }
}

/// `key=value` as typed: a key of letters, digits, `.`, `_` or `-`, and a value that is not empty.
pub fn split_pair(pair: &str) -> Result<(String, String)> {
    let Some((key, value)) = pair.split_once('=') else {
        crate::bail!("`{pair}` is not KEY=VALUE");
    };
    let (key, value) = (key.trim(), value.trim());
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    {
        crate::bail!("`{key}` is not a key: letters, digits, `.`, `_` and `-` only");
    }
    if value.is_empty() {
        crate::bail!("`{pair}` gives {key} no value");
    }
    Ok((key.to_string(), value.to_string()))
}

/// What a run was about, from `--on KEY=VALUE` (declared) and `--on-read KEY=COMMAND` (read now).
/// A key given twice is refused.
pub fn under_test(
    root: &Path,
    declared: &[String],
    reads: &[String],
) -> Result<BTreeMap<String, UnderTest>> {
    let mut out = BTreeMap::new();
    for pair in declared {
        let (key, value) = split_pair(pair)?;
        if out
            .insert(key.clone(), UnderTest::declared(&value))
            .is_some()
        {
            crate::bail!("{key} is given twice");
        }
    }
    for pair in reads {
        let (key, command) = split_pair(pair)?;
        if out.contains_key(&key) {
            crate::bail!("{key} is given twice");
        }
        let value = UnderTest::read(root, &key, &command)?;
        out.insert(key, value);
    }
    Ok(out)
}

/// What `meta` lacks of what `wanted` names: one line per key, empty when the run was about all of it.
pub fn missing_under_test(wanted: &BTreeMap<String, String>, meta: &Evidence) -> Vec<String> {
    wanted
        .iter()
        .filter_map(|(key, value)| match meta.under_test.get(key) {
            None => Some(format!("{key}={value} wanted; {} names no {key}", meta.id)),
            Some(got) if got.value != *value => Some(format!(
                "{key}={value} wanted; {} ran on {}",
                meta.id,
                got.describe(key)
            )),
            Some(_) => None,
        })
        .collect()
}

/// A log the bundle did not carry: what it was, as the sender recorded it, and nothing of its text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogOmitted {
    /// SHA-256 of the log the sender had, hex.
    pub sha256: String,
    /// Its size in bytes.
    pub size: u64,
    /// Why it is not here: `bundle exported without logs`.
    pub reason: String,
}

/// An artifact that is not with the evidence, and why.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotKept {
    pub path: String,
    pub why: String,
}

impl Default for Evidence {
    fn default() -> Self {
        Self {
            id: String::new(),
            label: String::new(),
            task: String::new(),
            plan_key: None,
            command: String::new(),
            cwd: String::new(),
            started: String::new(),
            duration_s: 0.0,
            exit_code: 0,
            timed_out: false,
            pipeline: false,
            argv: Vec::new(),
            head: String::new(),
            branch: String::new(),
            dirty: None,
            engineer: String::new(),
            platform: String::new(),
            artifacts: Vec::new(),
            layerfs: None,
            artifacts_not_kept: Vec::new(),
            under_test: BTreeMap::new(),
            testbed: None,
            sealed: false,
            log_omitted: None,
            path: None,
            unknown: None,
            tail: None,
        }
    }
}

fn store(project: &Project) -> PathBuf {
    paths::evidence_dir(&project.id())
}

fn day_dir(project: &Project, moment: util::Moment) -> PathBuf {
    store(project).join(moment.format("%Y-%m-%d").to_string())
}

pub(crate) fn private_mkdir(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    // Logs may echo secrets; keep them to this user.
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    Ok(())
}

/// Run ``command`` and persist the trail, returning the record (with `path` and `tail` filled in).
///
/// Both streams go into one `output.log` in the order they were written. On a
/// timeout the whole process group is terminated and the exit code is 124; a
/// command that cannot start is recorded as 127.
pub fn run_recorded(
    project: &Project,
    command: &CommandSpec,
    label: &str,
    task_id: &str,
    timeout: Option<f64>,
    artifacts: &[&str],
    stream: bool,
    cwd: Option<&Path>,
) -> Result<Evidence> {
    run_recorded_env(
        project,
        command,
        label,
        task_id,
        timeout,
        artifacts,
        stream,
        cwd,
        &[],
    )
}

/// [`run_recorded`] with variables added for the child alone. They are never set on this process:
/// its environment is every other child's too, and a mark taken back afterwards would take back a
/// mark this process was given itself.
#[allow(clippy::too_many_arguments)]
pub fn run_recorded_env(
    project: &Project,
    command: &CommandSpec,
    label: &str,
    task_id: &str,
    timeout: Option<f64>,
    artifacts: &[&str],
    stream: bool,
    cwd: Option<&Path>,
    extra_env: &[(String, String)],
) -> Result<Evidence> {
    run_recorded_about(
        project, command, label, task_id, timeout, artifacts, stream, cwd, extra_env, None,
    )
}

/// [`run_recorded_env`] for a run about a LayerFS Commit: what [`Evidence::layerfs`] says of it.
#[allow(clippy::too_many_arguments)]
pub fn run_recorded_about(
    project: &Project,
    command: &CommandSpec,
    label: &str,
    task_id: &str,
    timeout: Option<f64>,
    artifacts: &[&str],
    stream: bool,
    cwd: Option<&Path>,
    extra_env: &[(String, String)],
    about: Option<&Value>,
) -> Result<Evidence> {
    run_recorded_on(
        project,
        command,
        label,
        task_id,
        timeout,
        artifacts,
        stream,
        cwd,
        extra_env,
        about,
        &BTreeMap::new(),
    )
}

/// [`run_recorded_about`] for a run that names what it was about beyond the commit (#236).
#[allow(clippy::too_many_arguments)]
pub fn run_recorded_on(
    project: &Project,
    command: &CommandSpec,
    label: &str,
    task_id: &str,
    timeout: Option<f64>,
    artifacts: &[&str],
    stream: bool,
    cwd: Option<&Path>,
    extra_env: &[(String, String)],
    about: Option<&Value>,
    under_test: &BTreeMap<String, UnderTest>,
) -> Result<Evidence> {
    run_recorded_testbed(
        project,
        command,
        label,
        task_id,
        timeout,
        artifacts,
        stream,
        cwd,
        extra_env,
        about,
        under_test,
        &mut |_| None,
    )
}

/// [`run_recorded_on`] for a run on a verifiable environment (H8): once the command has ended, and
/// before the record is written and sealed, `after` is given the exit code and returns what the run
/// adds — the facts read again, the windows observed — so that it is sealed with the rest.
#[allow(clippy::too_many_arguments)]
pub fn run_recorded_testbed(
    project: &Project,
    command: &CommandSpec,
    label: &str,
    task_id: &str,
    timeout: Option<f64>,
    artifacts: &[&str],
    stream: bool,
    cwd: Option<&Path>,
    extra_env: &[(String, String)],
    about: Option<&Value>,
    under_test: &BTreeMap<String, UnderTest>,
    after: &mut dyn FnMut(i32) -> Option<crate::testbed::Record>,
) -> Result<Evidence> {
    run_recorded_full(
        project, command, label, task_id, timeout, artifacts, stream, cwd, extra_env, about,
        under_test, after, false,
    )
}

/// [`run_recorded_on`] for a gate or check run: files that the project's `[evidence] artifacts`
/// declares and that were written during the run are kept with the record (#265). Files that were
/// already there before the run began are not this run's artifacts.
#[allow(clippy::too_many_arguments)]
pub fn run_recorded_declared(
    project: &Project,
    command: &CommandSpec,
    label: &str,
    task_id: &str,
    timeout: Option<f64>,
    artifacts: &[&str],
    stream: bool,
    cwd: Option<&Path>,
    extra_env: &[(String, String)],
    about: Option<&Value>,
    under_test: &BTreeMap<String, UnderTest>,
) -> Result<Evidence> {
    run_recorded_full(
        project,
        command,
        label,
        task_id,
        timeout,
        artifacts,
        stream,
        cwd,
        extra_env,
        about,
        under_test,
        &mut |_| None,
        true,
    )
}

/// [`run_recorded_declared`] with an `after` hook for a verifiable environment (H8).
#[allow(clippy::too_many_arguments)]
pub fn run_recorded_declared_testbed(
    project: &Project,
    command: &CommandSpec,
    label: &str,
    task_id: &str,
    timeout: Option<f64>,
    artifacts: &[&str],
    stream: bool,
    cwd: Option<&Path>,
    extra_env: &[(String, String)],
    under_test: &BTreeMap<String, UnderTest>,
    after: &mut dyn FnMut(i32) -> Option<crate::testbed::Record>,
) -> Result<Evidence> {
    run_recorded_full(
        project, command, label, task_id, timeout, artifacts, stream, cwd, extra_env, None,
        under_test, after, true,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_recorded_full(
    project: &Project,
    command: &CommandSpec,
    label: &str,
    task_id: &str,
    timeout: Option<f64>,
    artifacts: &[&str],
    stream: bool,
    cwd: Option<&Path>,
    extra_env: &[(String, String)],
    about: Option<&Value>,
    under_test: &BTreeMap<String, UnderTest>,
    after: &mut dyn FnMut(i32) -> Option<crate::testbed::Record>,
    declared: bool,
) -> Result<Evidence> {
    // Capture before launch. A review that lands while this command runs
    // cannot make the command evidence of the newly reviewed plan.
    let plan_key = if task_id.starts_with("T-") && !task_id.contains(['/', '\\']) {
        crate::tasks::load(task_id)
            .ok()
            .filter(|task| task.id == task_id)
            .and_then(|task| task.reviewed_plan_key())
    } else {
        None
    };
    let started = util::now();
    let evidence_id = util::new_id("E")?;
    let directory = day_dir(project, started).join(&evidence_id);
    private_mkdir(&store(project))?;
    private_mkdir(&directory)?;
    let shown = shown_command(command);
    let workdir = cwd
        .map(Path::to_path_buf)
        .unwrap_or_else(|| project.root.clone());
    let argv = inner_argv(command, &workdir);
    let log_path = directory.join("output.log");

    let wall = Instant::now();
    // A zero timeout is no timeout, as in the Python.
    let deadline = match timeout {
        Some(seconds) if seconds.is_finite() && seconds > 0.0 => {
            wall.checked_add(Duration::try_from_secs_f64(seconds).unwrap_or(Duration::MAX))
        }
        _ => None,
    };
    let mut log = File::create(&log_path)?;
    // Files written from this moment on count as this run's; mtimes come from the filesystem's clock.
    // A filesystem that stores whole seconds rounds the mtime of a file written in the same second
    // down, so the mark is the start of that second: a file written during the run never reads older.
    let written_since = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|elapsed| SystemTime::UNIX_EPOCH + Duration::from_secs(elapsed.as_secs()))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let outcome = run_into_log(command, &workdir, extra_env, &mut log, deadline, stream);
    drop(log);
    let (exit_code, timed_out) = match outcome {
        Ok(pair) => pair,
        Err(error) => {
            return Err(HarnessError::new(format!(
                "{}: {}",
                log_path.display(),
                error
            )))
        }
    };
    // Hundredths of a second, with a floor of 0.01 for a run that did happen: a recorded run that
    // took less than 5 ms is still a measured run, not a zero — `evolve queue` reads a positive
    // duration as "this task has recorded runs" and a 0.0 would make a real run look like none.
    let duration = ((wall.elapsed().as_secs_f64() * 100.0).round() / 100.0).max(0.01);

    let status = util::git_status_lines(&project.root);
    let head = util::git_head(&project.root);
    let mut meta = Evidence {
        id: evidence_id,
        label: label.to_string(),
        task: task_id.to_string(),
        plan_key,
        command: shown,
        pipeline: is_pipeline(command),
        argv,
        cwd: if workdir == project.root {
            ".".to_string()
        } else {
            project.relative(&workdir)
        },
        started: util::iso(started),
        duration_s: duration,
        exit_code,
        timed_out,
        head,
        branch: util::git_branch(&project.root),
        dirty: status.map(|lines| !lines.is_empty()),
        engineer: config::load_engineer()?.engineer.id,
        platform: platform(),
        artifacts: Vec::new(),
        layerfs: about.cloned(),
        artifacts_not_kept: Vec::new(),
        under_test: under_test.clone(),
        testbed: after(exit_code),
        sealed: true,
        log_omitted: None,
        path: None,
        unknown: None,
        tail: None,
    };
    let mut kept_bytes = 0u64;
    for artifact in artifacts {
        match keep_artifact(project, &directory, artifact, &mut kept_bytes) {
            Ok(saved) => meta.artifacts.push(saved),
            Err(why) => meta.artifacts_not_kept.push(NotKept {
                path: artifact.to_string(),
                why,
            }),
        }
    }
    if declared {
        let declared_paths = crate::contract::declared_artifacts(project);
        if !declared_paths.is_empty() {
            let already = meta.artifacts.clone();
            let (kept, lost) = keep_declared(
                project,
                &directory,
                &declared_paths,
                written_since,
                &mut kept_bytes,
                &already,
            );
            meta.artifacts.extend(kept);
            meta.artifacts_not_kept.extend(lost);
        }
    }
    util::write_json(
        &directory.join("meta.json"),
        &serde_json::to_value(&meta).map_err(|error| HarnessError::new(error.to_string()))?,
        util::PRIVATE_MODE,
    )?;
    crate::seal::add(&store(project), &meta.id, &meta.started, &directory)?;
    // Off unless configured; a failed mirror is queued and never fails the recorded run.
    crate::mirror::after_record(project, &directory);
    util::append_jsonl(
        &store(project).join("index.jsonl"),
        &util::object(vec![
            ("id", Value::String(meta.id.clone())),
            ("at", Value::String(meta.started.clone())),
            ("label", Value::String(label.to_string())),
            ("task", Value::String(task_id.to_string())),
            ("exit_code", Value::from(exit_code)),
            ("duration_s", Value::from(duration)),
            ("head", Value::String(meta.head.chars().take(12).collect())),
            (
                "command_key",
                Value::String(util::digest(&meta.command, 32)),
            ),
            ("command", Value::String(util::one_line(&meta.command, 160))),
        ]),
    )?;
    journal::log(
        "evidence",
        Some(project),
        vec![
            ("id", Value::String(meta.id.clone())),
            ("label", Value::String(label.to_string())),
            ("task", Value::String(task_id.to_string())),
            ("exit_code", Value::from(exit_code)),
            ("duration_s", Value::from(duration)),
        ],
    );
    meta.path = Some(directory.to_string_lossy().into_owned());
    meta.tail = Some(tail(
        &log_path,
        if exit_code == 0 {
            TAIL_LINES_PASS
        } else {
            TAIL_LINES_FAIL
        },
    ));
    let output = meta.tail.clone().unwrap_or_default();
    // The record stands whatever becomes of this note.
    meta.unknown = crate::far::ended(
        Some(project),
        &meta.command,
        &meta.cwd,
        exit_code,
        timed_out,
        &output,
    )
    .unwrap_or(None);
    Ok(meta)
}

/// Whether a shell line runs a pipeline, so what it exits with is its last stage's status.
///
/// Quote-aware, because `grep 'a|b' file` is one program and `a || b` is a list, not a pipe. Only
/// the text is read, never the machine. Asking the shell for `pipefail` instead was the obvious
/// fix and is a trap: it is not in POSIX, and dash -- `/bin/sh` on Debian and Ubuntu, so on most
/// machines this runs on -- answers `Illegal option -o pipefail` on stderr and runs the line
/// anyway. That seals the same pass while passing a test written on a machine whose `/bin/sh` is
/// bash. Reaching for bash where it exists would be worse still: the sealed verdict would then
/// differ between two machines running the same command, and a record is worth having only
/// because it can be checked again.
pub(crate) fn pipeline_in(line: &str) -> bool {
    let bytes = line.as_bytes();
    let (mut single, mut double) = (false, false);
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            // Inside single quotes a backslash is a character like any other.
            b'\\' if !single => index += 1,
            b'\'' if !double => single = !single,
            b'"' if !single => double = !double,
            b'|' if !single && !double => {
                if bytes.get(index + 1) == Some(&b'|') {
                    index += 1;
                } else {
                    return true;
                }
            }
            _ => {}
        }
        index += 1;
    }
    false
}

/// Whether this run's exit status is a pipeline's last stage rather than the command's answer.
///
/// An argv is run with no shell, so a `|` in one of its arguments is one of its characters -- with
/// one exception that is not a corner case but the common one: `harness prove -- sh -c '<line>'`
/// arrives here as an argv whose program is a shell, and that line is a shell line like any other.
/// The first version of this looked only at [`CommandSpec::Shell`], compiled, passed its own unit
/// tests, and did not mark the very run the issue reported.
fn is_pipeline(command: &CommandSpec) -> bool {
    match command {
        CommandSpec::Shell(line) => pipeline_in(line),
        CommandSpec::Args(parts) | CommandSpec::Client(parts) => {
            shell_line(parts).is_some_and(pipeline_in)
        }
    }
}

/// The line an argv hands to a shell, when that is what it does: the argument after `-c` (or after
/// a cluster that ends in it, as in `sh -ec`) of a program named like a shell.
fn shell_line(parts: &[String]) -> Option<&str> {
    let program = Path::new(parts.first()?).file_name()?.to_str()?;
    if !matches!(
        program,
        "sh" | "bash" | "dash" | "zsh" | "ksh" | "ash" | "busybox"
    ) {
        return None;
    }
    let at = parts.iter().position(|part| {
        part.starts_with('-')
            && part.len() > 1
            && part.ends_with('c')
            && part[1..].chars().all(|flag| flag.is_ascii_alphabetic())
    })?;
    parts.get(at + 1).map(String::as_str)
}

pub(crate) fn shown_command(command: &CommandSpec) -> String {
    match command {
        CommandSpec::Shell(line) => line.clone(),
        CommandSpec::Args(parts) | CommandSpec::Client(parts) => parts
            .iter()
            .map(|part| shell_quote(part))
            .collect::<Vec<_>>()
            .join(" "),
    }
}

/// An argv as a shell line reads it back: words quoted where they need to be.
pub fn argv_text(argv: &[String]) -> String {
    argv.iter()
        .map(|part| shell_quote(part))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The commands a recorded run carries inside it, as exact argv word lists in the order written
/// (#458).
///
/// Only what the outer `command` does not already spell out: the commands a script, make target or
/// package script the command names runs. The entry point is read the way harness reads entry
/// points — outside the repository too, since a flag in a scratchpad script is the deciding input
/// a record could not show — and the commands its text runs are listed, a shell line carried inside
/// (`sh -c '…'`) flattened to the commands it carries. A plain command that names no such entry
/// point carries nothing inside: the `command` field already holds its words.
fn inner_argv(command: &CommandSpec, workdir: &Path) -> Vec<Vec<String>> {
    let directory = workdir.to_string_lossy().into_owned();
    let mut out: Vec<Vec<String>> = Vec::new();
    match command {
        CommandSpec::Shell(line) => collect_entries_of_line(line, &directory, 0, &mut out),
        CommandSpec::Args(parts) | CommandSpec::Client(parts) => {
            if let Some(line) = shell_line(parts) {
                collect_entries_of_line(line, &directory, 0, &mut out);
            } else if let Some(first) = parts.first() {
                let segment = crate::shell::Segment {
                    words: parts.clone(),
                    program: first.clone(),
                    cwd: directory.clone(),
                    ..Default::default()
                };
                collect_entries(std::slice::from_ref(&segment), &directory, 0, &mut out);
            }
        }
    }
    out
}

fn collect_entries_of_line(line: &str, directory: &str, depth: usize, out: &mut Vec<Vec<String>>) {
    let segments = crate::shell::parse(line, directory, None);
    collect_entries(&segments, directory, depth, out);
}

fn collect_entries(
    segments: &[crate::shell::Segment],
    directory: &str,
    depth: usize,
    out: &mut Vec<Vec<String>>,
) {
    if depth >= crate::scripts::LEVELS {
        return;
    }
    for segment in segments {
        if segment.words.is_empty() {
            continue;
        }
        let here = if segment.cwd.is_empty() {
            directory
        } else {
            segment.cwd.as_str()
        };
        // A shell handed a command line is read as the line it carries, and the reader puts the
        // carrier beside what it carries, the carried commands already flattened into this same
        // list (#459): the carrier's own words only repeat the line.
        if shell_line(&segment.words).is_some() {
            continue;
        }
        let Some((_entry, inner, next)) = crate::scripts::recorded_body(segment, here) else {
            continue;
        };
        // The entry point's own text is what the run carried inside: list its commands exactly,
        // and follow an entry point one of them names one level deeper.
        for inner_segment in &inner {
            if inner_segment.words.is_empty() {
                continue;
            }
            let inner_here = if inner_segment.cwd.is_empty() {
                next.as_str()
            } else {
                inner_segment.cwd.as_str()
            };
            if shell_line(&inner_segment.words).is_some() {
                continue;
            }
            out.push(inner_segment.words.clone());
            collect_entries(
                std::slice::from_ref(inner_segment),
                inner_here,
                depth + 1,
                out,
            );
        }
    }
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

fn build_command(command: &CommandSpec, workdir: &Path, extra_env: &[(String, String)]) -> Command {
    let mut built = match command {
        CommandSpec::Shell(line) => {
            let mut built = Command::new("sh");
            built.arg("-c").arg(line);
            built
        }
        CommandSpec::Args(parts) | CommandSpec::Client(parts) => {
            let mut built = Command::new(&parts[0]);
            built.args(&parts[1..]);
            built
        }
    };
    built.current_dir(workdir);
    // A command that is run for its output does not speak for the human who asked for it.
    built
        .env_remove("HARNESS_HUMAN_CHANNEL")
        .env_remove(crate::snapshot::accept::SHOWN);
    if matches!(command, CommandSpec::Client(_)) {
        for name in crate::front::of_the_session() {
            built.env_remove(name);
        }
    }
    built.envs(extra_env.iter().map(|(key, value)| (key, value)));
    built
}

/// Spawn the command with both streams merged into one pipe, then pump the pipe into `log`.
///
/// The child leads its own process group, so a timeout takes the whole tree and
/// never our neighbours. `harness: cannot start: …` in the log is exit 127.
fn run_into_log(
    command: &CommandSpec,
    workdir: &Path,
    extra_env: &[(String, String)],
    log: &mut File,
    deadline: Option<Instant>,
    stream: bool,
) -> io::Result<(i32, bool)> {
    if matches!(command, CommandSpec::Args(parts) | CommandSpec::Client(parts) if parts.is_empty())
    {
        log.write_all(b"harness: cannot start: an empty command\n")?;
        return Ok((127, false));
    }
    util::forget_said(); // it may write to any repository
    let (read_end, write_end) = private_pipe()?;
    // From before the command starts: no signal finds it running and nobody who would stop it.
    let watch = stop::Watch::new();
    let spawned = (|| -> io::Result<std::process::Child> {
        // `try_clone` keeps the copies close-on-exec; the child gets them as its streams only.
        let child_stdout = Stdio::from(write_end.try_clone()?);
        let child_stderr = Stdio::from(write_end.try_clone()?);
        Ok(build_command(command, workdir, extra_env)
            .stdin(util::null())
            .stdout(child_stdout)
            .stderr(child_stderr)
            .process_group(0) // its own group: a timeout takes the whole tree, never our neighbours
            .spawn()?)
    })();
    let mut child = match spawned {
        Ok(child) => {
            // The gate runs in its own group. If this process dies, the place slot stays
            // held until that group is gone.
            crate::place_slots::note_group(child.id());
            crate::drive_guard::note_group(child.id());
            child
        }
        Err(error) => {
            log.write_all(format!("harness: cannot start: {}\n", error).as_bytes())?;
            return Ok((127, false));
        }
    };
    // The spawned Command was a temporary inside the closure above: its Stdio copies dropped with it,
    // closing the parent-side write ends. Our last copy must close too, or EOF never arrives.
    drop(write_end);
    pump(
        &mut child,
        read_end.as_raw_fd(),
        log,
        deadline,
        stream,
        watch,
    )
}

/// A pipe (read end, write end) that no child inherits by accident: both ends are close-on-exec.
///
/// This process must be the only reader. A child that held the read end too would never get
/// EPIPE after this process died: it would block on the full pipe and keep its place slot.
fn private_pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [-1 as RawFd; 2];
    // Set in the same call where the system can: another thread may spawn at any moment.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    // SAFETY: room for the two descriptors the call writes.
    let made = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) };
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    // SAFETY: room for the two descriptors the call writes.
    let made = unsafe { libc::pipe(fds.as_mut_ptr()) };
    if made != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: two fresh descriptors nobody else owns; each is closed when its owner drops.
    let ends = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    // macOS has no pipe2.
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    for fd in fds {
        // SAFETY: a descriptor `ends` owns.
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(ends)
}

/// Copy the child's output to the log (and optionally our stdout) until it ends.
///
/// Reads answer `poll`, one second at a time, so a deadline is honoured even
/// while output keeps coming; when the command has ended, whatever a stray
/// grandchild still holds open is drained once and not waited for.
///
/// When a signal tells this process to stop, the command is stopped, nothing is recorded and this does not return.
fn pump(
    child: &mut std::process::Child,
    read_fd: RawFd,
    log: &mut File,
    deadline: Option<Instant>,
    stream: bool,
    watch: stop::Watch,
) -> io::Result<(i32, bool)> {
    let mut timed_out = false;
    let mut redactor = crate::secrets::Redactor::inherited();
    let read = pump_loop(
        child,
        read_fd,
        log,
        deadline,
        stream,
        &watch,
        &mut timed_out,
        &mut redactor,
    );
    let rest = redactor.finish();
    if timed_out {
        end_run(child, &watch);
    }
    // `finally`: give the child ten seconds, then take the whole group down.
    let code = collect(child, &watch);
    if watch.told().is_some() {
        watch.end();
    }
    read?;
    log.write_all(&rest)?;
    if stream {
        echo(&rest);
    }
    if timed_out {
        log.write_all(b"\nharness: timed out; the process group was terminated\n")?;
        return Ok((124, true));
    }
    Ok((code, false))
}

/// Not a caller of `util::run_timed`, and deliberately so (#442). That one waits on a child whose
/// output two helper threads read to EOF, and kills the child alone. This reads one `poll(2)`-watched
/// descriptor without blocking, so the deadline is checked between reads rather than only between
/// looks at the child; it writes what it reads through a [`crate::secrets::Redactor`] into the log as
/// it arrives; and after the deadline the whole process group is ended, which is the only way a streamed
/// command's grandchildren stop. A caller that wants none of that wants `util::capture`.
#[allow(clippy::too_many_arguments)]
fn pump_loop(
    child: &mut std::process::Child,
    read_fd: RawFd,
    log: &mut File,
    deadline: Option<Instant>,
    stream: bool,
    watch: &stop::Watch,
    timed_out: &mut bool,
    redactor: &mut crate::secrets::Redactor,
) -> io::Result<()> {
    let mut buffer = [0u8; 65536];
    set_nonblocking(read_fd);
    loop {
        if watch.told().is_some() {
            return Ok(());
        }
        let tick = match deadline {
            Some(deadline) => match deadline.checked_duration_since(Instant::now()) {
                Some(remaining) if !remaining.is_zero() => remaining.min(Duration::from_secs(1)),
                _ => {
                    *timed_out = true;
                    return Ok(());
                }
            },
            None => Duration::from_secs(1),
        };
        let mut watched = [libc::pollfd {
            fd: read_fd,
            events: libc::POLLIN,
            revents: 0,
        }];
        // SAFETY: one descriptor we own, watched for one tick.
        let ready = unsafe {
            libc::poll(
                watched.as_mut_ptr(),
                1 as libc::nfds_t,
                tick.as_millis() as i32,
            )
        };
        if ready > 0 && watched[0].revents & libc::POLLIN != 0 {
            // SAFETY: read_fd is an open pipe the poll said was readable; it is set non-blocking.
            let got = unsafe { libc::read(read_fd, buffer.as_mut_ptr().cast(), buffer.len()) };
            if got > 0 {
                let chunk = redactor.push(&buffer[..got as usize]);
                log.write_all(&chunk)?;
                if stream {
                    echo(&chunk);
                }
            } else if got == 0 {
                return Ok(()); // end of the pipe: the command is done writing
            } else {
                let error = io::Error::last_os_error();
                let interrupted = matches!(error.raw_os_error(), Some(code) if code == libc::EAGAIN || code == libc::EWOULDBLOCK || code == libc::EINTR);
                if !interrupted {
                    return Err(error);
                }
            }
        } else if child.try_wait().map(|gone| gone.is_some()).unwrap_or(true) {
            // The command ended; anything a stray grandchild still holds open is not worth waiting for.
            let rest = redactor.push(&drain(read_fd));
            if !rest.is_empty() {
                log.write_all(&rest)?;
                if stream {
                    echo(&rest);
                }
            }
            return Ok(());
        }
    }
}

/// The child's exit code once it is gone: ten seconds of patience, or none when this process was told to stop,
/// then the whole group.
fn collect(child: &mut std::process::Child, watch: &stop::Watch) -> i32 {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let told = watch.told().is_some();
        match child.try_wait() {
            Ok(Some(status)) if !told => return exit_code_of(status),
            Ok(None) if !told && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(5))
            }
            _ => {
                end_run(child, watch);
                return child.wait().map(exit_code_of).unwrap_or(1);
            }
        }
    }
}

fn exit_code_of(status: std::process::ExitStatus) -> i32 {
    match status.code() {
        Some(code) => code,
        // A signal, as the Python reports it: negative.
        None => -status.signal().unwrap_or(0),
    }
}

/// End what the command still runs: its process group, with the signal that told this process to stop or with TERM,
/// and the gates it started through the queue, which are in groups of their own. All of them have the same few seconds.
fn end_run(child: &mut std::process::Child, watch: &stop::Watch) {
    let (told, began) = (watch.told(), Instant::now());
    let grace = stop::grace(told.is_some().into());
    stop::group(child.id(), told.unwrap_or(libc::SIGTERM), grace, || {
        let _ = child.try_wait();
    });
    // `harness queue run` ends its gate itself, unless it is too old to, or was killed just now for taking too long.
    for gate in crate::place_slots::started_in(child.id(), &watch.since) {
        stop::group(
            gate,
            libc::SIGTERM,
            grace.saturating_sub(began.elapsed()),
            || (),
        );
    }
}

/// Whatever sits in the pipe right now, read in one go.
fn drain(read_fd: RawFd) -> Vec<u8> {
    let mut buffer = vec![0u8; 1 << 20];
    // SAFETY: an open descriptor we own, set non-blocking before this.
    let got = unsafe { libc::read(read_fd, buffer.as_mut_ptr().cast(), buffer.len()) };
    if got > 0 {
        buffer.truncate(got as usize);
        buffer
    } else {
        Vec::new()
    }
}

fn set_nonblocking(fd: RawFd) {
    // SAFETY: an open descriptor we own.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags >= 0 {
        unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    }
}

/// Whether `path` (relative to the project root, `/`-separated) matches one of `globs`, and none
/// with a `!` in front does. A literal path with no glob also matches everything beneath it, so
/// `dist` means the directory tree.
fn declared_matches(globs: &[String], path: &str) -> bool {
    let one = |glob: &str| -> bool {
        let glob = glob.trim().trim_start_matches("./");
        if glob.is_empty() {
            return false;
        }
        if util::glob_match(path, glob) {
            return true;
        }
        let literal = !glob.contains(['*', '?', '[']);
        literal
            && (path == glob
                || path
                    .strip_prefix(glob)
                    .is_some_and(|rest| rest.starts_with('/')))
    };
    globs.iter().any(|glob| !glob.starts_with('!') && one(glob))
        && !globs
            .iter()
            .any(|glob| glob.strip_prefix('!').is_some_and(one))
}

/// Whether some file under directory `dir` (relative, `/`-separated, empty for the root) could match
/// one of the positive `globs`: a directory that cannot hold a match is not walked.
fn may_hold_declared(globs: &[String], dir: &str) -> bool {
    let dir_segments: Vec<&str> = if dir.is_empty() {
        Vec::new()
    } else {
        dir.split('/').collect()
    };
    globs.iter().any(|glob| {
        let glob = glob.trim().trim_start_matches("./");
        if glob.is_empty() || glob.starts_with('!') {
            return false;
        }
        let segments: Vec<&str> = glob.split('/').collect();
        let mut i = 0;
        for segment in &segments {
            if *segment == "**" {
                return true;
            }
            let Some(have) = dir_segments.get(i) else {
                return true; // the glob is deeper than the directory: descend
            };
            if !util::glob_match(have, segment) {
                return false;
            }
            i += 1;
        }
        // Every segment of the glob is used up. A literal path matches everything beneath it, so a
        // directory at or below it may hold matches; a glob without `**` stops at its own depth.
        let last = segments.last().copied().unwrap_or("");
        let literal = !last.contains(['*', '?', '[']);
        literal || i >= dir_segments.len()
    })
}

/// Keep the files under the project's declared artifact paths that were written since `written_since`
/// (#265). Files older than that are not this run's artifacts and are left alone, not listed.
/// Anything that matches and is over a limit is listed with the reason. Files already kept by name
/// (`already`) are not kept a second time.
fn keep_declared(
    project: &Project,
    directory: &Path,
    globs: &[String],
    written_since: SystemTime,
    kept_bytes: &mut u64,
    already: &[String],
) -> (Vec<String>, Vec<NotKept>) {
    let mut found: Vec<(String, PathBuf, u64)> = Vec::new();
    let mut visits = 0usize;
    collect_declared(
        &project.root,
        &project.root,
        globs,
        written_since,
        &mut visits,
        &mut found,
    );
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let mut kept = Vec::new();
    let mut lost = Vec::new();
    let target_dir = directory.join("artifacts");
    for (relative, source, size) in found {
        // Already kept by name: the same file, or a file inside a directory a named artifact copied.
        let covered = already.iter().any(|kept| {
            relative == *kept
                || relative
                    .strip_prefix(kept.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        });
        if covered {
            continue;
        }
        if size > ARTIFACT_FILE_LIMIT {
            lost.push(NotKept {
                path: relative,
                why: format!(
                    "over the artifact size limit: {} is more than {}",
                    util::human_size(size),
                    util::human_size(ARTIFACT_FILE_LIMIT)
                ),
            });
            continue;
        }
        if *kept_bytes + size > ARTIFACT_RUN_LIMIT {
            lost.push(NotKept {
                path: relative,
                why: format!(
                    "over the per-run artifact limit: this run already keeps {}, and {} more is more than {}",
                    util::human_size(*kept_bytes),
                    util::human_size(size),
                    util::human_size(ARTIFACT_RUN_LIMIT)
                ),
            });
            continue;
        }
        if let Err(error) = fs::create_dir_all(&target_dir) {
            lost.push(NotKept {
                path: relative,
                why: format!("the copy failed: {error}"),
            });
            continue;
        }
        let target = target_dir.join(&relative);
        if fs::symlink_metadata(&target).is_ok() {
            lost.push(NotKept {
                path: relative,
                why: "another artifact of this run has the same name".to_string(),
            });
            continue;
        }
        if let Some(parent) = target.parent() {
            if let Err(error) = fs::create_dir_all(parent) {
                lost.push(NotKept {
                    path: relative,
                    why: format!("the copy failed: {error}"),
                });
                continue;
            }
        }
        if let Err(error) = fs::copy(&source, &target) {
            let _ = fs::remove_file(&target);
            lost.push(NotKept {
                path: relative,
                why: format!("the copy failed: {error}"),
            });
            continue;
        }
        *kept_bytes += size;
        kept.push(relative);
    }
    (kept, lost)
}

/// Walk the project for declared artifact files written since `written_since`. Symlinks are not
/// followed, `.git` is never walked, and a directory that cannot hold a match is skipped.
fn collect_declared(
    root: &Path,
    dir: &Path,
    globs: &[String],
    written_since: SystemTime,
    visits: &mut usize,
    out: &mut Vec<(String, PathBuf, u64)>,
) {
    if *visits >= DECLARED_SCAN_LIMIT {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if *visits >= DECLARED_SCAN_LIMIT {
            return;
        }
        *visits += 1;
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if meta.file_type().is_dir() {
            if name == ".git" {
                continue;
            }
            let relative = match path.strip_prefix(root) {
                Ok(relative) => relative.to_string_lossy().replace('\\', "/"),
                Err(_) => continue,
            };
            if may_hold_declared(globs, &relative) {
                collect_declared(root, &path, globs, written_since, visits, out);
            }
        } else if meta.file_type().is_file() {
            let relative = match path.strip_prefix(root) {
                Ok(relative) => relative.to_string_lossy().replace('\\', "/"),
                Err(_) => continue,
            };
            if !declared_matches(globs, &relative) {
                continue;
            }
            let fresh = meta
                .modified()
                .map(|at| at >= written_since)
                .unwrap_or(false);
            if fresh {
                out.push((relative, path.clone(), meta.len()));
            }
        }
    }
}

/// Keep one artifact (a file or a directory tree, symlinks kept as links) with the evidence;
/// the error says why it was not kept.
fn keep_artifact(
    project: &Project,
    directory: &Path,
    artifact: &str,
    kept_bytes: &mut u64,
) -> std::result::Result<String, String> {
    let source = Path::new(artifact);
    let source = if source.is_absolute() {
        source.to_path_buf()
    } else {
        project.root.join(source)
    };
    if !source.exists() {
        return Err("no such file or directory".to_string());
    }
    let size = util::dir_size(&source);
    if size > ARTIFACT_FILE_LIMIT {
        return Err(format!(
            "over the artifact size limit: {} is more than {}",
            util::human_size(size),
            util::human_size(ARTIFACT_FILE_LIMIT)
        ));
    }
    if *kept_bytes + size > ARTIFACT_RUN_LIMIT {
        return Err(format!(
            "over the per-run artifact limit: this run already keeps {}, and {} more is more than {}",
            util::human_size(*kept_bytes),
            util::human_size(size),
            util::human_size(ARTIFACT_RUN_LIMIT)
        ));
    }
    let target_dir = directory.join("artifacts");
    if let Err(error) = fs::create_dir(&target_dir) {
        if error.kind() != io::ErrorKind::AlreadyExists {
            return Err(error.to_string());
        }
    }
    let name = source
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    let target = target_dir.join(name);
    if fs::symlink_metadata(&target).is_ok() {
        return Err("another artifact of this run has the same name".to_string());
    }
    let copied = if source.is_dir() {
        copy_tree(&source, &target)
    } else {
        fs::copy(&source, &target).map(|_| ())
    };
    if let Err(error) = copied {
        // Half a copy would pass for the artifact.
        let _ = if target.is_dir() {
            fs::remove_dir_all(&target)
        } else {
            fs::remove_file(&target)
        };
        return Err(format!("the copy failed: {error}"));
    }
    *kept_bytes += size;
    Ok(project.relative(&source))
}

/// `shutil.copytree(..., symlinks=True)`: the tree with its links, without directory mtimes.
fn copy_tree(source: &Path, target: &Path) -> io::Result<()> {
    fs::create_dir(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let destination = target.join(entry.file_name());
        let meta = fs::symlink_metadata(entry.path())?;
        if meta.file_type().is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(entry.path())?, &destination)?;
        } else if meta.is_dir() {
            copy_tree(&entry.path(), &destination)?;
        } else {
            fs::copy(entry.path(), &destination)?;
        }
    }
    Ok(())
}

/// The last ``lines`` lines of a log, read from a window at most 64 KiB from the end.
pub fn tail(log_path: &Path, lines: usize) -> String {
    let size = match fs::metadata(log_path).map(|meta| meta.len()) {
        Ok(size) => size,
        Err(_) => return String::new(),
    };
    let mut handle = match File::open(log_path) {
        Ok(handle) => handle,
        Err(_) => return String::new(),
    };
    {
        use std::io::{Read, Seek, SeekFrom};
        if handle
            .seek(SeekFrom::Start(size.saturating_sub(TAIL_WINDOW_BYTES)))
            .is_err()
        {
            return String::new();
        }
        let mut bytes = Vec::new();
        if handle.read_to_end(&mut bytes).is_err() {
            return String::new();
        }
        let text = String::from_utf8_lossy(&bytes);
        let mut lines_of: Vec<&str> = text
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .collect();
        if text.ends_with('\n') {
            lines_of.pop();
        }
        let start = lines_of.len().saturating_sub(lines);
        lines_of[start..].join("\n")
    }
}

/// One line a report can carry: check, evidence id, verdict, duration and commit.
pub fn receipt(meta: &Evidence) -> String {
    let verdict = if meta.exit_code == 0 {
        // Still a pass -- the verdict is not changed, only told truthfully. A reader who sees this
        // knows the 0 came from the end of a pipe and not from the command (#472).
        if meta.pipeline {
            "PASS(last of pipe)".to_string()
        } else {
            "PASS".to_string()
        }
    } else if crate::far::unknown(meta).is_some() {
        format!("RESULT UNKNOWN({})", meta.exit_code)
    } else if meta.timed_out {
        "TIMEOUT".to_string()
    } else {
        format!("FAIL({})", meta.exit_code)
    };
    let command = util::one_line(&meta.command, 120);
    let label = util::one_line(&meta.label, 80);
    let check = if label.is_empty() || label == command {
        command
    } else {
        format!("{label} — {command}")
    };
    let on = if meta.under_test.is_empty() {
        String::new()
    } else {
        format!(
            " on {}",
            meta.under_test
                .iter()
                .map(|(key, got)| format!("{key}={}", got.value))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    format!(
        "{} ({}) {} {:.1}s @{}{}{}",
        check,
        meta.id,
        verdict,
        meta.duration_s,
        head_or_nogit(meta),
        dirty_mark(meta),
        on
    )
}

fn head_or_nogit(meta: &Evidence) -> String {
    let commit = meta
        .layerfs
        .as_ref()
        .and_then(|about| about.get("commit")?.as_str());
    let head = if let Some(commit) = commit {
        commit
    } else if meta.head.is_empty() {
        "nogit"
    } else {
        meta.head.as_str()
    };
    head.chars().take(10).collect()
}

fn dirty_mark(meta: &Evidence) -> &'static str {
    if meta.dirty.unwrap_or(false) {
        "+dirty"
    } else {
        ""
    }
}

// --- reading ----------------------------------------------------------------------------------------

/// The raw evidence index rows of one project, oldest first. Read-only, by project id: a report
/// that has no checkout (only the engineer home) can still count the runs.
pub fn index_rows(project_id: &str) -> Vec<Value> {
    util::read_jsonl(&paths::evidence_dir(project_id).join("index.jsonl"))
}

/// The project ids that have an evidence store under the engineer's home (read-only).
pub fn store_dirs() -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(store_of_home(&paths::home()))
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.path().is_dir())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found.dedup();
    found
}

/// The index records of this project, filtered by task, limited to the last ``limit`` (0: all).
pub fn entries(project: &Project, limit: usize, task_id: &str) -> Vec<Value> {
    entries_by_id(&project.id(), limit, task_id)
}

/// [`entries`] for a project named by its id: a command that has only the engineer home (the
/// registry's current project, `--project <id>`) can list its runs without a checkout.
pub fn entries_by_id(project_id: &str, limit: usize, task_id: &str) -> Vec<Value> {
    let mut records: Vec<Value> =
        util::read_jsonl(&paths::evidence_dir(project_id).join("index.jsonl"))
            .into_iter()
            .filter(|record| {
                task_id.is_empty() || record.get("task").and_then(Value::as_str) == Some(task_id)
            })
            .collect();
    if limit > 0 && records.len() > limit {
        records.drain(..records.len() - limit);
    }
    records
}

/// Say that a run answers for `key`: a command on one tree in one environment. The latest one said does.
pub fn answers_for(project: &Project, key: &str, evidence_id: &str) -> Result<()> {
    util::append_jsonl(
        &store(project).join("answers.jsonl"),
        &util::object(vec![
            ("key", Value::String(key.to_string())),
            ("id", Value::String(evidence_id.to_string())),
        ]),
    )
}

/// The run that answers for `key`, if it passed and its record is kept as it was written.
pub fn passed_for(project: &Project, key: &str) -> Option<Evidence> {
    let row = util::read_jsonl(&store(project).join("answers.jsonl"))
        .into_iter()
        .rfind(|row| row.get("key").and_then(Value::as_str) == Some(key))?;
    load_intact(project, row.get("id")?.as_str()?)
        .ok()
        .filter(|run| run.exit_code == 0 && !run.timed_out)
}

/// The directory holding one evidence id, newest day first.
pub fn locate(project: &Project, evidence_id: &str) -> Option<PathBuf> {
    locate_in(&store(project), evidence_id)
}

/// The evidence store of one engineer home: the directory holding one subdirectory per project.
pub fn store_of_home(home: &Path) -> PathBuf {
    home.join("evidence")
}

/// What names one engineer home's evidence store, so a record read on another machine can say
/// **where** the evidence it points at was recorded: `<machine>:<engineer home>:<digest>`, where
/// the digest is the first 8 hex of the SHA-256 of the store's path.
///
/// Two homes on one machine are two stores (the digest differs), and no home path is written into
/// the record. Neither part is proof: a machine says its own name, and a copied record keeps the
/// name of the machine it was written on. It says where to look, not that anything is there.
pub fn store_id(home: &Path) -> String {
    let machine = crate::machine::own_name();
    // The home is canonicalized, not the store: the id must be the same before and after the
    // store's directory is first created.
    let home = util::realpath(home);
    let store = store_of_home(&home);
    let engineer = home
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!(
        "{machine}:{engineer}:{}",
        util::digest(&store.to_string_lossy(), 8)
    )
}

/// Whether one engineer home holds an evidence id in any of its projects, read-only: the worker
/// record names evidence ids without naming a project, and `harness worker check` looks them up.
pub fn locate_in_home(home: &Path, evidence_id: &str) -> Option<PathBuf> {
    let projects = store_of_home(home);
    let mut found: Vec<PathBuf> = fs::read_dir(&projects)
        .ok()?
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.path())
        .collect();
    found.sort();
    found
        .iter()
        .find_map(|project| locate_in(project, evidence_id))
}

pub(crate) fn locate_in(store: &Path, evidence_id: &str) -> Option<PathBuf> {
    if !store.is_dir() {
        return None;
    }
    let mut days: Vec<PathBuf> = match fs::read_dir(store) {
        Ok(entries) => entries.flatten().map(|entry| entry.path()).collect(),
        Err(_) => return None,
    };
    days.sort_by(|a, b| b.to_string_lossy().cmp(&a.to_string_lossy()));
    days.into_iter().find_map(|day| {
        day.join(evidence_id)
            .is_dir()
            .then_some(day.join(evidence_id))
    })
}

/// Whether an engineer home already holds `id` in any of its projects, and whether its
/// `meta.json` and (when carried) `output.log` are byte-for-byte what a bundle carries: `None` when
/// the id is not there, `Some(true)` when it is there with the same content, `Some(false)` when it
/// differs. `log_bytes` is `None` for a bundle that did not carry the raw log: a record whose log
/// was omitted matches one that has no `output.log` and says so in `meta.json`.
pub fn bundled_present(
    home: &Path,
    evidence_id: &str,
    meta_bytes: &[u8],
    log_bytes: Option<&[u8]>,
) -> Option<bool> {
    let directory = locate_in_home(home, evidence_id)?;
    Some(bundled_same(&directory, meta_bytes, log_bytes))
}

/// Whether the evidence record at `<home>/evidence/<project>/<day>/<id>` is byte-for-byte what a
/// bundle carries: `None` when that directory is not there, `Some(true)` when it is the same,
/// `Some(false)` when it holds different content.
pub fn bundled_at(
    home: &Path,
    project: &str,
    day: &str,
    evidence_id: &str,
    meta_bytes: &[u8],
    log_bytes: Option<&[u8]>,
) -> Option<bool> {
    let directory = home
        .join("evidence")
        .join(project)
        .join(day)
        .join(evidence_id);
    if !directory.is_dir() {
        return None;
    }
    Some(bundled_same(&directory, meta_bytes, log_bytes))
}

fn bundled_same(directory: &Path, meta_bytes: &[u8], log_bytes: Option<&[u8]>) -> bool {
    if fs::read(directory.join("meta.json")).ok().as_deref() != Some(meta_bytes) {
        return false;
    }
    match log_bytes {
        Some(log_bytes) => {
            fs::read(directory.join("output.log")).ok().as_deref() == Some(log_bytes)
        }
        None => !directory.join("output.log").exists(),
    }
}

/// Write one evidence record imported from a bundle into the engineer home `home`'s store, under
/// its original project, day and id: `meta.json` and, when the bundle carried it, `output.log`
/// (mode 0600, the directory 0700), and one line in the project's `index.jsonl` so
/// `harness evidence list` shows it. `log_bytes` is `None` for a bundle exported without logs: the
/// record then keeps the command, exit code, commit and the log's digest and size (`log_omitted` in
/// `meta.json`), and has no `output.log`; the seal still covers what is there, and the record
/// stands as omitted, not verified.
pub fn write_in(
    home: &Path,
    project: &str,
    day: &str,
    evidence_id: &str,
    meta: &Evidence,
    meta_bytes: &[u8],
    log_bytes: Option<&[u8]>,
) -> Result<()> {
    let store = home.join("evidence").join(project);
    let directory = store.join(day).join(evidence_id);
    let private = |path: &Path| -> Result<()> {
        fs::create_dir_all(path)
            .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
        Ok(())
    };
    private(&store)?;
    private(&store.join(day))?;
    private(&directory)?;
    let meta_text = std::str::from_utf8(meta_bytes).map_err(|_| {
        HarnessError::new(format!("evidence {evidence_id}: meta.json is not UTF-8"))
    })?;
    // Kept byte for byte: a second import compares the record against what the first one wrote.
    util::parse_json(meta_text, &format!("evidence {evidence_id} meta.json"))?;
    util::atomic_write(&directory.join("meta.json"), meta_text, util::PRIVATE_MODE)?;
    let log_path = directory.join("output.log");
    if let Some(log_bytes) = log_bytes {
        fs::write(&log_path, log_bytes)
            .map_err(|error| HarnessError::new(format!("{}: {}", log_path.display(), error)))?;
        let _ = fs::set_permissions(&log_path, fs::Permissions::from_mode(0o600));
    }
    // From here on this store vouches for it: the bundle's own digests were checked before.
    crate::seal::add(&store, evidence_id, &meta.started, &directory)?;
    let index = store.join("index.jsonl");
    let already = util::read_jsonl(&index)
        .iter()
        .any(|record| record.get("id").and_then(Value::as_str) == Some(evidence_id));
    if !already {
        util::append_jsonl(
            &index,
            &util::object(vec![
                ("id", Value::String(meta.id.clone())),
                ("at", Value::String(meta.started.clone())),
                ("label", Value::String(meta.label.clone())),
                ("task", Value::String(meta.task.clone())),
                ("exit_code", Value::from(meta.exit_code)),
                ("duration_s", Value::from(meta.duration_s)),
                ("head", Value::String(meta.head.chars().take(12).collect())),
                (
                    "command_key",
                    Value::String(util::digest(&meta.command, 32)),
                ),
                ("command", Value::String(util::one_line(&meta.command, 160))),
            ]),
        )?;
    }
    Ok(())
}

/// The record of one run, with its directory.
pub fn load(project: &Project, evidence_id: &str) -> Result<Evidence> {
    let directory = locate(project, evidence_id).ok_or_else(|| {
        HarnessError::new(format!(
            "no evidence {} for project {} (expired or from another engineer?)",
            evidence_id,
            project.id()
        ))
    })?;
    read_at(&directory)
}

/// [`load`] for a run something is about to be concluded from: one that changed since is refused,
/// and one that arrived without its raw output (a bundle exported without logs) is refused too —
/// omitted is not verified.
pub fn load_intact(project: &Project, evidence_id: &str) -> Result<Evidence> {
    let meta = load(project, evidence_id)?;
    if crate::seal::omitted(&meta) {
        return Err(HarnessError::new(format!(
            "the record of {evidence_id} arrived without its raw output (omitted, not verified): \
             run the check again here"
        )));
    }
    match crate::seal::altered(&meta) {
        None => Ok(meta),
        Some(why) => Err(HarnessError::new(format!(
            "the record of {evidence_id} is not what was written when it ran ({why}): run the check again"
        ))),
    }
}

/// Why the record `evidence_id` in this project's store no longer counts: a changed file, an
/// unreadable `meta.json`, or a sealed record whose directory is gone. `None` when the record is
/// not here (another project or engineer) or is simply absent from a store that never sealed it.
pub fn altered_here(project: &Project, evidence_id: &str) -> Option<String> {
    let store = store(project);
    if let Some(directory) = locate_in(&store, evidence_id) {
        match read_at(&directory) {
            Ok(meta) => return crate::seal::altered(&meta),
            Err(error) => {
                let mut wrong = vec![format!(
                    "meta.json cannot be read ({})",
                    util::one_line(&error.message, 200)
                )];
                if let crate::seal::Standing::Altered(more) = crate::seal::standing_at(&directory) {
                    wrong.extend(more);
                }
                return Some(wrong.join("; "));
            }
        }
    }
    crate::seal::sealed_record(&store, evidence_id)
}

/// The directory of `evidence_id` wherever `load_anywhere` would look, without reading its
/// `meta.json`: so a record whose metadata is unreadable can still be shown as altered.
pub fn locate_anywhere(project: &Project, evidence_id: &str) -> Option<(PathBuf, Option<String>)> {
    locate_anywhere_by_id(&project.id(), evidence_id)
}

/// [`locate_anywhere`] for a project named by its id (no checkout in hand: the registry's current
/// project, `--project <id>`), as [`load_anywhere_by_id`] is to [`load_anywhere`].
pub fn locate_anywhere_by_id(
    project_id: &str,
    evidence_id: &str,
) -> Option<(PathBuf, Option<String>)> {
    if let Some(directory) = locate_in(&paths::evidence_dir(project_id), evidence_id) {
        return Some((directory, None));
    }
    for name in crate::machine::names() {
        let home = crate::machine::engineer_home(&name);
        if util::realpath(&home) == util::realpath(&paths::home()) {
            continue;
        }
        if crate::worker::cross_org_refusal(&home).is_some() {
            continue;
        }
        let store = home.join("evidence").join(project_id);
        if let Some(directory) = locate_in(&store, evidence_id) {
            return Some((directory, Some(name)));
        }
    }
    None
}

/// Where a run was found and, when it was not this engineer's, whose it is: an evidence id is
/// SHA-bound and can be re-checked by anyone, so `harness evidence show` may read a peer's record
/// on this machine — read-only, and never writing into their home.
#[derive(Debug)]
pub struct Found {
    pub evidence: Evidence,
    pub engineer: Option<String>,
}

/// [`load`] for the engineer in hand: their own store first, then every other engineer's store on
/// this machine for the same project, read-only.
pub fn load_anywhere(project: &Project, evidence_id: &str) -> Result<Found> {
    load_anywhere_by_id(&project.id(), evidence_id)
}

/// [`load_anywhere`] for a project named by its id (no checkout in hand: the registry's current
/// project, `--project <id>`).
pub fn load_anywhere_by_id(project_id: &str, evidence_id: &str) -> Result<Found> {
    let own = paths::evidence_dir(project_id);
    if let Some(directory) = locate_in(&own, evidence_id) {
        return Ok(Found {
            evidence: read_at(&directory)?,
            engineer: None,
        });
    }
    for name in crate::machine::names() {
        let home = crate::machine::engineer_home(&name);
        if util::realpath(&home) == util::realpath(&crate::paths::home()) {
            continue;
        }
        // Another organization's record is refused, not read: a worker in an organization reads
        // only evidence of its own organization (a home without a worker record has no
        // organization and stays readable, as old Engineer data did).
        if let Some(reason) = crate::worker::cross_org_refusal(&home) {
            let store = home.join("evidence").join(project_id);
            if locate_in(&store, evidence_id).is_some() {
                return Err(HarnessError::refused(reason));
            }
            continue;
        }
        let store = home.join("evidence").join(project_id);
        if let Some(directory) = locate_in(&store, evidence_id) {
            return Ok(Found {
                evidence: read_at(&directory)?,
                engineer: Some(name),
            });
        }
    }
    Err(HarnessError::new(format!(
        "no evidence {} for project {} (expired or from another engineer?)",
        evidence_id, project_id
    )))
}

/// [`load_anywhere_by_id`] for an evidence id with no project named: the current project first, then
/// every project in this engineer's evidence store (and every other engineer's, read-only). An id
/// is SHA-bound within its project; a run kept under another project is still found by id.
pub fn load_somewhere(evidence_id: &str, prefer: &str) -> Result<Found> {
    let mut stores: Vec<String> = Vec::new();
    if !prefer.is_empty() {
        stores.push(prefer.to_string());
    }
    if let Ok(entries) = fs::read_dir(store_of_home(&paths::home())) {
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for name in names {
            if !stores.contains(&name) {
                stores.push(name);
            }
        }
    }
    for project_id in &stores {
        if locate_in(&paths::evidence_dir(project_id), evidence_id).is_some() {
            return load_anywhere_by_id(project_id, evidence_id);
        }
    }
    if !prefer.is_empty() {
        return load_anywhere_by_id(prefer, evidence_id);
    }
    for name in crate::machine::names() {
        let home = crate::machine::engineer_home(&name);
        if util::realpath(&home) == util::realpath(&crate::paths::home()) {
            continue;
        }
        let Some(directory) = locate_in_home(&home, evidence_id) else {
            continue;
        };
        // Another organization's record is refused, not read (as [`load_anywhere_by_id`]).
        if let Some(reason) = crate::worker::cross_org_refusal(&home) {
            return Err(HarnessError::refused(reason));
        }
        return Ok(Found {
            evidence: read_at(&directory)?,
            engineer: Some(name),
        });
    }
    Err(HarnessError::new(format!(
        "no evidence {}: no project is selected and no project store holds it",
        evidence_id
    )))
}

pub(crate) fn read_at(directory: &Path) -> Result<Evidence> {
    let value = util::read_json_or(&directory.join("meta.json"), serde_json::json!({}))?;
    let mut meta: Evidence = serde_json::from_value(value).map_err(|error| {
        HarnessError::new(format!(
            "{}: {}",
            directory.join("meta.json").display(),
            error
        ))
    })?;
    meta.path = Some(directory.to_string_lossy().into_owned());
    Ok(meta)
}

/// Keep a copy of a file (a session transcript, a screenshot) with the evidence.
///
/// A hard link first: instant, and it survives the tool pruning its own copy; a
/// plain copy when the link cannot be made, and nothing at all above 64 MB. The inner error says why
/// it was not kept.
pub fn keep_file(
    project: &Project,
    source: &Path,
    name: &str,
) -> Result<std::result::Result<String, String>> {
    if !source.is_file() {
        return Ok(Err("no such file".to_string()));
    }
    let directory = day_dir(project, util::now()).join("sessions");
    private_mkdir(&store(project))?;
    private_mkdir(&directory)?;
    let target = directory.join(name);
    let _guard = crate::transcript_archive::lock(project)?;
    if name.ends_with(".jsonl") && crate::transcript_archive::enabled() {
        // A failed optimization must not lose an otherwise usable snapshot.
        if let Ok(Some(saved)) = crate::transcript_archive::save_new(source, &target) {
            return Ok(Ok(saved.to_string_lossy().into_owned()));
        }
    }
    if target.exists() {
        if let Err(error) = fs::remove_file(&target) {
            return Ok(Err(format!("the earlier copy cannot be replaced: {error}")));
        }
    }
    if fs::hard_link(source, &target).is_err() {
        let size = fs::symlink_metadata(source)
            .map(|meta| meta.len())
            .unwrap_or(0);
        if size > KEEP_COPY_LIMIT {
            return Ok(Err(format!(
                "{} is over the limit of {} for a copy",
                util::human_size(size),
                util::human_size(KEEP_COPY_LIMIT)
            )));
        }
        if let Err(error) = fs::copy(source, &target) {
            return Ok(Err(format!("the copy failed: {error}")));
        }
    }
    Ok(Ok(target.to_string_lossy().into_owned()))
}

/// Whether a link from harness's files to `source` can exist at all: both on one disk.
pub(crate) fn on_our_disk(source: &Path) -> bool {
    let device = |path: &Path| fs::metadata(path).map(|meta| meta.dev()).ok();
    let home = paths::home();
    let ours = home.ancestors().find_map(device);
    ours.is_some() && ours == device(source)
}

/// Link a file an agent tool wrote into the evidence of the project called `project_id`, under today.
///
/// Never a copy, unlike [`keep_file`]: one import would double gigabytes that way. The inner error says why
/// there is no link. The caller holds the project's transcript lock.
pub(crate) fn link_file(
    project_id: &str,
    source: &Path,
    name: &str,
) -> Result<std::result::Result<String, String>> {
    if !on_our_disk(source) {
        return Ok(Err(
            "the tool's files are on another disk than harness's".to_string()
        ));
    }
    let store = paths::evidence_dir(project_id);
    let target = store
        .join(util::now().format("%Y-%m-%d").to_string())
        .join("sessions")
        .join(name);
    let directory = target.parent().unwrap_or(&store);
    private_mkdir(&store)?;
    private_mkdir(
        &store
            .join(util::now().format("%Y-%m-%d").to_string())
            .join("sessions"),
    )?;
    private_mkdir(directory)?;
    let mut linked = fs::hard_link(source, &target);
    if linked
        .as_ref()
        .is_err_and(|error| error.kind() == std::io::ErrorKind::AlreadyExists)
    {
        // An import that was cut short, or what a session's end or an import kept earlier today. That stays when it
        // is this very file, or holds more than the tool's does now and is the last that does.
        let (there, own) = (fs::metadata(&target)?, fs::metadata(source)?);
        let same = (there.dev(), there.ino()) == (own.dev(), own.ino());
        if same || (there.nlink() == 1 && there.len() > own.len()) {
            return Ok(Ok(target.to_string_lossy().into_owned()));
        }
        fs::remove_file(&target)?;
        linked = fs::hard_link(source, &target);
    }
    Ok(match linked {
        Ok(()) => Ok(target.to_string_lossy().into_owned()),
        Err(error) => Err(format!("no link can be made to it ({})", error.kind())),
    })
}

// --- retention ----------------------------------------------------------------------------------------

/// Look at every file below `place`.
fn each_file(place: &Path, look: &mut dyn FnMut(&fs::Metadata)) {
    for entry in fs::read_dir(place).into_iter().flatten().flatten() {
        match entry.path().symlink_metadata() {
            Ok(meta) if meta.is_dir() => each_file(&entry.path(), look),
            Ok(meta) => look(&meta),
            Err(_) => {}
        }
    }
}

/// Day directories older than the retention period: (path, bytes that deleting them all in this order gives back).
/// A file goes with its last link: a transcript that its tool still has gives nothing back.
pub fn expired(project_id: Option<&str>) -> Result<Vec<(PathBuf, u64)>> {
    let days = config::load_engineer()?.retention.evidence_days;
    let retention = chrono::TimeDelta::try_days(days)
        .ok_or_else(|| HarnessError::new("that is more time than there is"))?;
    let cutoff = (util::now() - retention).format("%Y-%m-%d").to_string();
    let root = paths::home().join("evidence");
    let mut out = Vec::new();
    if !root.try_exists()? || !root.symlink_metadata()?.is_dir() {
        return Ok(out);
    }
    let mut stores: Vec<PathBuf> = fs::read_dir(&root)?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    stores.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
    for store in stores {
        let name = store
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !store.symlink_metadata()?.is_dir() || project_id.is_some_and(|chosen| name != chosen) {
            continue;
        }
        let mut days: Vec<PathBuf> = fs::read_dir(&store)?
            .flatten()
            .map(|entry| entry.path())
            .collect();
        days.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
        for day in days {
            let name = day
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            if day.symlink_metadata()?.is_dir()
                && name.len() == 10
                && name < cutoff
                && chrono::NaiveDate::parse_from_str(&name, "%Y-%m-%d").is_ok()
            {
                out.push((day, 0));
            }
        }
    }
    reclaimable(&mut out);
    Ok(out)
}

/// Recount after excluding protected days: a link into a kept day does not free the file.
pub(crate) fn reclaimable(days: &mut [(PathBuf, u64)]) {
    let mut links: BTreeMap<(u64, u64), u64> = BTreeMap::new();
    for (day, size) in days {
        *size = 0;
        each_file(day, &mut |meta| {
            let found = links.entry((meta.dev(), meta.ino())).or_default();
            *found += 1;
            *size += if *found == meta.nlink() {
                meta.len()
            } else {
                0
            };
        });
    }
}

/// Remove the given day directories and their index lines; returns the bytes freed.
pub fn purge(day_dirs: &[(PathBuf, u64)]) -> Result<u64> {
    let mut freed = 0;
    for (day, size) in day_dirs {
        let store = day
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let name = day
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Serialize day removal with task GC moving individual receipts out of a day.
        let _retention = util::locked(&store.join("retention"), util::LOCK_TIMEOUT)?;
        let ids: Vec<String> = fs::read_dir(day)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        fs::remove_dir_all(day)?;
        crate::seal::forget(&store, &ids)?;
        freed += size.saturating_sub(util::dir_size(day)); // only what went
        let index = store.join("index.jsonl");
        if index.is_file() {
            let _guard = util::locked(&index, util::LOCK_TIMEOUT)?;
            let kept: Vec<Value> = util::read_jsonl(&index)
                .into_iter()
                .filter(|record| {
                    !record
                        .get("at")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .starts_with(&name)
                        // A retained receipt keeps its original timestamp and index row.
                        || record.get("id").and_then(Value::as_str).is_some_and(|id| {
                            !id.contains('/') && store.join("retained").join(id).is_dir()
                        })
                })
                .collect();
            let mut text = String::new();
            for record in &kept {
                text.push_str(&util::json_line(record)?);
            }
            util::atomic_write(&index, &text, util::DEFAULT_MODE)?;
        }
    }
    Ok(freed)
}

/// ``Darwin 25.1.0 / rust 1.85.0`` — where this evidence was produced.
///
/// The system and release come from `uname` through libc: Python's
/// `platform.system()` and `platform.release()` read the same two fields, and
/// `std::env::consts::OS` names them differently ("macos"). std keeps no
/// compiler version: `build.rs` asks the compiler and hands the answer on as
/// `RUSTC_VERSION`; without it the record says "unknown".
pub(crate) fn platform() -> String {
    let (system, release) = uname();
    format!(
        "{} {} / rust {}",
        system,
        release,
        option_env!("RUSTC_VERSION").unwrap_or("unknown")
    )
}

fn uname() -> (String, String) {
    // SAFETY: the struct is libc-owned memory, written by uname before it is read.
    let mut names: libc::utsname = unsafe { std::mem::zeroed() };
    // SAFETY: `names` outlives the call and is writable for its whole size.
    if unsafe { libc::uname(&mut names) } == 0 {
        return (c_field(&names.sysname), c_field(&names.release));
    }
    (std::env::consts::OS.to_string(), "unknown".to_string())
}

fn c_field(field: &[libc::c_char]) -> String {
    let bytes: Vec<u8> = field
        .iter()
        .take_while(|char| **char != 0)
        .map(|char| *char as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};

    /// A scratch engineer home with an adopted repository called `demo` and an engineer called `ada-test`.
    fn sandbox(prefix: &str) -> (Home, PathBuf, Project) {
        let home = Home::new(prefix);
        let repo = home.dir.path().join("repo");
        testutil::repository(&repo);
        std::fs::create_dir_all(repo.join(".harness")).unwrap();
        std::fs::write(
            repo.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n",
        )
        .unwrap();
        // The adoption is committed: a clean tree is what the receipt's dirty mark means something about.
        testutil::git(&repo, &["git", "add", "-A"]);
        testutil::git(
            &repo,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "-m",
                "adopt harness",
            ],
        );
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let project = Project::new(&repo);
        (home, repo, project)
    }

    fn run(project: &Project, command: &CommandSpec) -> Result<Evidence> {
        run_recorded(project, command, "", "", None, &[], false, None)
    }

    fn shell(project: &Project, line: &str) -> Result<Evidence> {
        run(project, &CommandSpec::Shell(line.to_string()))
    }

    fn log(meta: &Evidence) -> String {
        std::fs::read_to_string(
            Path::new(meta.path.as_deref().expect("path set")).join("output.log"),
        )
        .unwrap()
    }

    /// Gone means gone: a zombie holds nothing (it answers signal 0, so it is asked over `ps`).
    fn process_gone(pid: u32) -> bool {
        if let Some((state, _parent, _started, _name)) = crate::lineage::proc_stat(pid) {
            return state == "Z" || state == "X";
        }
        let (code, out, _) = util::capture(
            &util::strings(&["ps", "-o", "stat=", "-p", &pid.to_string()]),
            &std::env::temp_dir(),
            util::GIT_TIMEOUT,
            &[],
        );
        if code != 0 {
            return true;
        }
        let state = out.trim();
        state.is_empty() || state.starts_with('Z')
    }

    #[test]
    fn variables_given_to_a_child_reach_it_and_nobody_else() {
        let (mut home, _repo, project) = sandbox("evidence-env-");
        // This process carries a mark of its own: a run made for a child leaves it as it was.
        home.set_more("HARNESS_DRIVEN", "keep me");
        let meta = run_recorded_env(
            &project,
            &CommandSpec::Args(vec![
                "sh".to_string(),
                "-c".to_string(),
                "echo \"$HARNESS_DELEGATED|$HARNESS_DRIVEN\"".to_string(),
            ]),
            "",
            "",
            None,
            &[],
            false,
            None,
            &[("HARNESS_DELEGATED".to_string(), "1".to_string())],
        )
        .unwrap();
        assert_eq!(log(&meta).trim(), "1|keep me");
        assert!(
            std::env::var("HARNESS_DELEGATED")
                .unwrap_or_default()
                .is_empty(),
            "this process was not marked"
        );
        assert_eq!(std::env::var("HARNESS_DRIVEN").unwrap(), "keep me");
    }

    #[test]
    fn no_end_of_the_output_pipe_outlives_an_exec() {
        let (read_end, write_end) = private_pipe().unwrap();
        for end in [&read_end, &write_end, &write_end.try_clone().unwrap()] {
            // SAFETY: an open descriptor this test owns.
            let flags = unsafe { libc::fcntl(end.as_raw_fd(), libc::F_GETFD) };
            assert_eq!(flags & libc::FD_CLOEXEC, libc::FD_CLOEXEC);
        }
    }

    #[test]
    fn a_run_keeps_command_exit_code_output_and_commit() {
        let (_home, repo, project) = sandbox("evidence-");
        let command = "echo out; echo err >&2; exit 3";
        let meta = shell(&project, command).unwrap();
        assert_eq!(meta.command, command);
        assert_eq!(meta.exit_code, 3);
        assert!(!meta.timed_out);
        assert_eq!(meta.head, util::git(&repo, &["rev-parse", "HEAD"]).1);
        assert_eq!(meta.branch, "main");
        assert_eq!(meta.label, "");
        assert_eq!(meta.task, "");
        assert_eq!(meta.engineer, "ada-test");
        assert_eq!(log(&meta), "out\nerr\n");
        assert_eq!(meta.tail.as_deref(), Some("out\nerr"));
        let parts: Vec<&str> = meta.id.split('-').collect();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0], "E");
        assert_eq!(parts[1].len(), 8, "the day, so ids sort by it");
        assert_eq!(parts[2].len(), 6);
    }

    #[test]
    fn a_review_landing_mid_run_does_not_backdate_its_evidence() {
        let (home, _, project) = sandbox("plan-at-launch-");
        let task = "T-mid-run";
        let dir = crate::tasks::task_dir(task);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(crate::tasks::TASK_FILE);
        let update = home.dir.path().join("reviewed.json");
        let mut record = serde_json::json!({"id":task,"plan":{"rev":"v1"}});
        util::write_json(&file, &record, util::PRIVATE_MODE).unwrap();
        record["plan"]["review"] = serde_json::json!({"verdict":"pass"});
        util::write_json(&update, &record, util::PRIVATE_MODE).unwrap();
        let replace = CommandSpec::Args(vec![
            "cp".into(),
            update.to_string_lossy().into_owned(),
            file.to_string_lossy().into_owned(),
        ]);
        let proof = run_recorded(&project, &replace, "", task, None, &[], false, None).unwrap();
        assert_eq!(proof.exit_code, 0);
        assert!(load_intact(&project, &proof.id).unwrap().plan_key.is_none());
        let after = run_recorded(&project, &replace, "", task, None, &[], false, None).unwrap();
        assert_eq!(
            load_intact(&project, &after.id).unwrap().plan_key,
            Some(util::digest(&record["plan"].to_string(), 64))
        );
    }

    #[test]
    fn the_record_survives_on_disk() {
        let (home, _repo, project) = sandbox("evidence-");
        let meta = shell(&project, "echo kept").unwrap();
        let loaded = load(&project, &meta.id).unwrap();
        for same in [
            (&meta.id, &loaded.id),
            (&meta.command, &loaded.command),
            (&meta.started, &loaded.started),
            (&meta.cwd, &loaded.cwd),
        ] {
            assert_eq!(same.0, same.1);
        }
        assert_eq!(meta.exit_code, loaded.exit_code);
        assert_eq!(meta.head, loaded.head);
        assert_eq!(meta.duration_s, loaded.duration_s);
        assert_eq!(meta.dirty, loaded.dirty);
        assert_eq!(loaded.path, meta.path);
        let expected = paths::home().join("evidence").join("demo");
        assert!(
            Path::new(meta.path.as_deref().unwrap()).starts_with(&expected),
            "{} under {}",
            meta.path.as_deref().unwrap(),
            expected.display()
        );
        let _ = home;
    }

    #[test]
    fn an_unknown_evidence_id_is_refused() {
        let (_home, _repo, project) = sandbox("evidence-");
        assert!(load(&project, "E-20260101-000000").is_err());
        let error = load_anywhere(&project, "E-20260101-000000").unwrap_err();
        assert!(error.message.contains("no evidence"), "{}", error.message);
    }

    #[test]
    fn evidence_recorded_by_another_engineer_on_this_machine_is_found_read_only() {
        let (home, _repo, project) = sandbox("evidence-peer-");
        let meta = shell(&project, "true").unwrap();
        // A second engineer on the same machine, with a roster that keeps `default` answering.
        let grace = crate::machine::engineer_home("grace");
        std::fs::create_dir_all(&grace).unwrap();
        std::fs::write(
            grace.join("engineer.toml"),
            "[engineer]\nid = \"grace-sre\"\nname = \"Grace\"\n",
        )
        .unwrap();
        util::atomic_write(
            &crate::machine::roster_path(),
            &format!("default = \"{}\"\n", crate::machine::DEFAULT_NAME),
            0o644,
        )
        .unwrap();
        // Move this engineer's evidence directory into grace's home: it is now hers.
        let mine = paths::home().join("evidence").join(project.id());
        let hers = grace.join("evidence").join(project.id());
        std::fs::create_dir_all(hers.parent().unwrap()).unwrap();
        std::fs::rename(&mine, &hers).unwrap();
        assert!(
            locate(&project, &meta.id).is_none(),
            "not this engineer's any more"
        );
        let found = load_anywhere(&project, &meta.id).unwrap();
        assert_eq!(found.evidence.id, meta.id);
        assert_eq!(found.engineer.as_deref(), Some("grace"));
        assert_eq!(found.evidence.exit_code, 0);
        let _ = home;
    }

    #[test]
    fn an_argv_command_is_recorded_shell_quoted() {
        let (_home, _repo, project) = sandbox("evidence-");
        let meta = run(
            &project,
            &CommandSpec::Args(vec![
                "printf".into(),
                "%s|".into(),
                "two words".into(),
                "it's".into(),
            ]),
        )
        .unwrap();
        assert_eq!(meta.command, "printf '%s|' 'two words' 'it'\"'\"'s'");
        assert_eq!(log(&meta), "two words|it's|");
    }

    #[test]
    fn a_command_runs_in_the_workspace_unless_told_otherwise() {
        let (_home, repo, project) = sandbox("evidence-");
        let here = shell(&project, "pwd").unwrap();
        assert_eq!(
            util::realpath(Path::new(log(&here).trim())),
            util::realpath(&repo)
        );
        assert_eq!(here.cwd, ".");
        std::fs::create_dir(repo.join("sub")).unwrap();
        let there = run_recorded(
            &project,
            &CommandSpec::Shell("pwd".into()),
            "",
            "",
            None,
            &[],
            false,
            Some(&repo.join("sub")),
        )
        .unwrap();
        assert_eq!(
            util::realpath(Path::new(log(&there).trim())),
            util::realpath(&repo.join("sub"))
        );
        assert_eq!(there.cwd, "sub");
    }

    #[test]
    fn a_command_that_reads_stdin_gets_end_of_file_instead_of_hanging() {
        let (_home, _repo, project) = sandbox("evidence-");
        let meta = run_recorded(
            &project,
            &CommandSpec::Shell("cat; echo after".into()),
            "",
            "",
            Some(util::HANGS.as_secs_f64()),
            &[],
            false,
            None,
        )
        .unwrap();
        assert_eq!(meta.exit_code, 0);
        assert_eq!(log(&meta), "after\n");
    }

    #[test]
    fn a_command_that_cannot_start_is_recorded_as_exit_127() {
        let (_home, _repo, project) = sandbox("evidence-");
        let meta = run(
            &project,
            &CommandSpec::Args(vec!["no-such-program-for-harness-tests".into()]),
        )
        .unwrap();
        assert_eq!(meta.exit_code, 127);
        assert!(
            log(&meta).contains("harness: cannot start"),
            "{}",
            log(&meta)
        );
        assert_eq!(entries(&project, 1, "")[0]["exit_code"], 127);
    }

    #[test]
    fn a_timeout_kills_the_whole_process_group_and_is_reported() {
        let (home, _repo, project) = sandbox("evidence-timeout-");
        let pid_file = home.dir.path().join("grandchild.pid");
        let line = format!(
            "sleep 600 & echo $! > '{}'; echo started; wait",
            pid_file.display()
        );
        let stopped_after = |seconds: f64| {
            let started = Instant::now();
            let command = CommandSpec::Shell(line.clone());
            let meta =
                run_recorded(&project, &command, "", "", Some(seconds), &[], false, None).unwrap();
            assert!(
                started.elapsed() < util::HANGS,
                "it waited for the background child"
            );
            assert!(meta.timed_out);
            assert_eq!(meta.exit_code, 124);
            meta
        };
        // How far a command gets in its time is the machine's business: the one that is looked at has started.
        let meta = [0.5, 5.0, 50.0]
            .into_iter()
            .map(stopped_after)
            .find(|meta| log(meta).contains("started"))
            .expect("it did not start in 50 s");
        assert!(log(&meta).contains("harness: timed out; the process group was terminated"));
        assert!(receipt(&meta).contains(" TIMEOUT "), "{}", receipt(&meta));
        let grandchild: u32 = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let until = Instant::now() + util::HANGS;
        while !process_gone(grandchild) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            process_gone(grandchild),
            "the background child outlived the timeout"
        );
    }

    #[test]
    fn a_timeout_ends_the_gates_that_a_queue_run_left_behind_and_no_others() {
        // This command stands in for a `harness queue run` that ends at TERM without ending its gate, or that gets no
        // further than the gate's first process. It writes the queue's record of itself.
        let (_home, _repo, project) = sandbox("evidence-queue-");
        let gate = || {
            Command::new("sh")
                .args(["-c", "sleep 600 & exec sleep 600"])
                .process_group(0)
                .spawn()
                .unwrap()
        };
        let (undated, halved) = (gate(), gate());
        let (mut earlier, mut later, mut neighbour) = (gate(), gate(), gate());
        let mut stranger = Command::new("sleep");
        // SAFETY: `setsid` is async-signal-safe, and nothing else runs between fork and exec.
        unsafe {
            stranger.arg("600").pre_exec(|| match libc::setsid() {
                -1 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            });
        }
        let mut stranger = stranger.spawn().unwrap();
        let state = paths::home().join("places/one/gate-slots.json");
        std::fs::create_dir_all(state.parent().unwrap()).unwrap();
        let holder = |pgid: &str, gate: &std::process::Child, start: &str, since: &str| {
            let group = gate.id();
            format!(
                r#"{{"pgid": {pgid}, "group": {group}, "group_start": "{start}", "since": "{since}"}}"#
            )
        };
        let holders = [
            // As an older version writes it, and as this one does.
            holder("$$", &undated, "", "$now"),
            holder(
                "$$",
                &halved,
                &crate::lineage::start_of(halved.id()).unwrap(),
                "$now",
            ),
            // The group of its `queue run` had the same number, an hour ago.
            holder(
                "$$",
                &earlier,
                "",
                &util::iso(util::now() - chrono::Duration::hours(1)),
            ),
            // These two have the number of a gate that has ended.
            holder("$$", &later, "1.000000", "$now"),
            holder("$$", &stranger, "", "$now"),
            holder("1", &neighbour, "", "$now"),
        ];
        let line = format!(
            "trap 'kill -KILL {}; exit' TERM\nnow=$(date -u +%Y-%m-%dT%H:%M:%SZ)\ncat > '{}' <<END\n{{\"holders\": [{}]}}\nEND\necho recorded; sleep 600 & while :; do wait; done",
            halved.id(),
            state.display(),
            holders.join(", "),
        );
        // What has ended is gone only when somebody asks how it ended.
        let left = [undated, halved]
            .map(|mut gate| (gate.id(), std::thread::spawn(move || gate.wait().unwrap())));
        let told = [0.5, 5.0, 50.0].into_iter().any(|seconds| {
            let command = CommandSpec::Shell(line.clone());
            let meta =
                run_recorded(&project, &command, "", "", Some(seconds), &[], false, None).unwrap();
            assert!(meta.timed_out);
            log(&meta).contains("recorded")
        });
        let runs_on = left.map(|(group, ended)| {
            let runs_on = stop::alive(group);
            // SAFETY: the group of a gate that this test started, if it is still there.
            unsafe { libc::killpg(group as libc::pid_t, libc::SIGKILL) };
            ended.join().unwrap();
            runs_on
        });
        let others = [&mut earlier, &mut later, &mut stranger, &mut neighbour].map(|gate| {
            let ended = gate.try_wait().unwrap();
            // SAFETY: as above.
            unsafe { libc::killpg(gate.id() as libc::pid_t, libc::SIGKILL) };
            gate.wait().unwrap();
            ended
        });
        assert!(told, "it did not start in 50 s");
        assert_eq!(runs_on, [false; 2], "a gate that it left runs on");
        assert_eq!(others, [None; 4], "what is not ours was ended");
    }

    #[test]
    fn artifacts_are_copied_into_the_evidence() {
        let (_home, repo, project) = sandbox("evidence-");
        std::fs::write(repo.join("report.html"), "<h1>ok</h1>\n").unwrap();
        std::fs::create_dir_all(repo.join("screens")).unwrap();
        std::fs::write(repo.join("screens/home.png"), "png-bytes").unwrap();
        let meta = run_recorded(
            &project,
            &CommandSpec::Shell("true".into()),
            "",
            "",
            None,
            &["report.html", "screens", "missing.png"],
            false,
            None,
        )
        .unwrap();
        assert_eq!(
            meta.artifacts,
            vec!["report.html".to_string(), "screens".to_string()]
        );
        let kept = Path::new(meta.path.as_deref().unwrap()).join("artifacts");
        assert_eq!(
            std::fs::read_to_string(kept.join("report.html")).unwrap(),
            "<h1>ok</h1>\n"
        );
        assert_eq!(
            std::fs::read_to_string(kept.join("screens/home.png")).unwrap(),
            "png-bytes"
        );
        assert!(!kept.join("missing.png").exists());
    }

    #[test]
    fn an_artifact_outlives_the_file_it_was_copied_from() {
        let (_home, repo, project) = sandbox("evidence-");
        std::fs::write(repo.join("report.html"), "first\n").unwrap();
        let meta = run_recorded(
            &project,
            &CommandSpec::Shell("true".into()),
            "",
            "",
            None,
            &[&repo.join("report.html").to_string_lossy()],
            false,
            None,
        )
        .unwrap();
        std::fs::write(repo.join("report.html"), "overwritten\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(
                Path::new(meta.path.as_deref().unwrap()).join("artifacts/report.html")
            )
            .unwrap(),
            "first\n"
        );
        assert_eq!(
            load(&project, &meta.id).unwrap().artifacts,
            vec!["report.html".to_string()]
        );
    }

    #[test]
    fn a_recorded_run_takes_positive_time_even_when_it_is_fast() {
        // A command that returns at once is still a measured run: its duration is floored at
        // 0.01 s, never 0.0, so a reader can tell "a run happened" from "no run recorded".
        let (_home, _repo, project) = sandbox("evidence-duration-");
        let meta = run_recorded(
            &project,
            &CommandSpec::Shell("true".into()),
            "",
            "T-1",
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        assert!(
            meta.duration_s >= 0.01,
            "a fast run records at least 0.01 s, not {}",
            meta.duration_s
        );
        let loaded = load(&project, &meta.id).unwrap();
        assert_eq!(loaded.duration_s, meta.duration_s);
    }

    #[test]
    fn a_pipe_is_read_from_the_text_and_a_quoted_bar_is_not_one() {
        for line in [
            "exit 7 | tail",
            "a|b",
            "cargo test 2>&1 | tail -5",
            "a | b | c",
        ] {
            assert!(pipeline_in(line), "{line:?} runs a pipeline");
        }
        for line in [
            "echo hi",
            // A list, not a pipe: the status is that of whichever side ran last.
            "make || echo failed",
            // One program, whose argument happens to hold the character.
            "grep 'a|b' file",
            "grep \"a|b\" file",
            // Escaped outside quotes.
            "echo a\\|b",
        ] {
            assert!(!pipeline_in(line), "{line:?} does not run a pipeline");
        }
    }

    #[test]
    fn a_shell_behind_an_argv_still_hands_its_line_to_a_shell() {
        let argv = |line: &str| {
            ["sh", "-c", line]
                .iter()
                .map(|part| part.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(shell_line(&argv("exit 7 | tail")), Some("exit 7 | tail"));
        assert_eq!(shell_line(&argv("echo hi")), Some("echo hi"));
        let clustered: Vec<String> = ["bash", "-ec", "a | b"]
            .iter()
            .map(|part| part.to_string())
            .collect();
        assert_eq!(shell_line(&clustered), Some("a | b"));
        let full: Vec<String> = ["/bin/sh", "-c", "a | b"]
            .iter()
            .map(|part| part.to_string())
            .collect();
        assert_eq!(
            shell_line(&full),
            Some("a | b"),
            "a path to a shell is a shell"
        );
        // Not a shell, and a shell with no line to run.
        let grep: Vec<String> = ["grep", "-c", "a|b", "file"]
            .iter()
            .map(|part| part.to_string())
            .collect();
        assert_eq!(
            shell_line(&grep),
            None,
            "-c is grep's own flag, and grep is not a shell"
        );
        let bare: Vec<String> = ["sh", "script.sh"]
            .iter()
            .map(|part| part.to_string())
            .collect();
        assert_eq!(shell_line(&bare), None);
    }

    #[test]
    fn a_failing_command_behind_a_pipe_is_not_sealed_as_a_plain_pass() {
        let (_home, _repo, project) = sandbox("evidence-");
        // The shape the issue reported: `harness prove -- sh -c '<line>'` is an argv, and the
        // first fix for this looked only at `Shell` and so left that very run unmarked.
        let piped = run_recorded(
            &project,
            &CommandSpec::Args(
                ["sh", "-c", "exit 7 | tail"]
                    .iter()
                    .map(|part| part.to_string())
                    .collect(),
            ),
            "",
            "T-1",
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        // The shell's rule, not ours: the status is the last stage's, and it is 0. The verdict is
        // left alone and the record says where the 0 came from (#472).
        assert_eq!(
            piped.exit_code, 0,
            "the shell hands back the last stage's status"
        );
        assert!(piped.pipeline, "the record says the command was a pipeline");
        assert!(
            receipt(&piped).contains("PASS(last of pipe)"),
            "a reader is told the 0 is the end of a pipe: {}",
            receipt(&piped)
        );

        // The same failure without the pipe, to show what the pipe cost.
        let bare = run_recorded(
            &project,
            &CommandSpec::Args(
                ["sh", "-c", "exit 7"]
                    .iter()
                    .map(|part| part.to_string())
                    .collect(),
            ),
            "",
            "T-1",
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        assert_eq!(bare.exit_code, 7);
        assert!(!bare.pipeline);
        assert!(receipt(&bare).contains("FAIL(7)"), "{}", receipt(&bare));

        // An ordinary run is untouched, in the record and in the file it stores.
        let plain = run_recorded(
            &project,
            &CommandSpec::Shell("echo hi".into()),
            "",
            "T-1",
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        assert!(!plain.pipeline);
        assert!(receipt(&plain).contains("PASS"), "{}", receipt(&plain));
        assert!(!receipt(&plain).contains("pipe"), "{}", receipt(&plain));
        let directory = Path::new(plain.path.as_deref().unwrap());
        let stored = std::fs::read_to_string(directory.join("meta.json")).unwrap();
        assert!(
            !stored.contains("pipeline"),
            "a run that is not a pipeline stores no such key: {stored}"
        );
    }

    #[test]
    fn entries_lists_the_runs_filtered_by_task_and_limited_to_the_latest() {
        let (_home, _repo, project) = sandbox("evidence-");
        let first = run_recorded(
            &project,
            &CommandSpec::Shell("echo 1".into()),
            "",
            "T-1",
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        let second = run_recorded(
            &project,
            &CommandSpec::Shell("echo 2".into()),
            "",
            "T-2",
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        let third = run_recorded(
            &project,
            &CommandSpec::Shell("echo 3".into()),
            "",
            "T-1",
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        let by_task: Vec<String> = entries(&project, 20, "T-1")
            .iter()
            .map(|e| e["id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(by_task, vec![first.id, third.id]);
        let latest: Vec<String> = entries(&project, 2, "")
            .iter()
            .map(|e| e["command"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(latest, vec!["echo 2", "echo 3"]);
        assert_eq!(second.command, "echo 2");
        assert_eq!(entries(&project, 0, "").len(), 3);
        assert!(entries(&project, 20, "T-9").is_empty());
    }

    #[test]
    fn the_receipt_states_the_verdict_duration_commit_and_command() {
        let (_home, repo, project) = sandbox("evidence-");
        let passed = shell(&project, "true").unwrap();
        let failed = shell(&project, "exit 3").unwrap();
        let head = util::git(&repo, &["rev-parse", "HEAD"]).1;
        let head10: String = head.chars().take(10).collect();
        let passed_receipt = receipt(&passed);
        assert!(
            passed_receipt.contains(&format!("true ({}) PASS ", passed.id)),
            "{}",
            passed_receipt
        );
        assert!(
            passed_receipt.ends_with(&format!("s @{}", head10)),
            "{}",
            passed_receipt
        );
        let failed_receipt = receipt(&failed);
        assert!(
            failed_receipt.contains(&format!("exit 3 ({}) FAIL(3) ", failed.id)),
            "{}",
            failed_receipt
        );
        assert!(failed_receipt.ends_with(&format!("@{}", head10)));
    }

    #[test]
    fn the_receipt_marks_a_tree_with_uncommitted_changes() {
        let (_home, repo, project) = sandbox("evidence-");
        std::fs::write(repo.join("wip.txt"), "not committed\n").unwrap();
        let meta = shell(&project, "true").unwrap();
        assert_eq!(meta.dirty, Some(true));
        assert!(receipt(&meta).contains("+dirty"), "{}", receipt(&meta));
    }

    #[test]
    fn the_evidence_store_is_private_to_this_user() {
        let (_home, _repo, project) = sandbox("evidence-");
        let meta = shell(&project, "echo secret-ish").unwrap();
        let store = paths::home().join("evidence").join("demo");
        assert_eq!(
            fs::metadata(&store).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(meta.path.as_deref().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(Path::new(meta.path.as_deref().unwrap()).join("meta.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    // --- retention -------------------------------------------------------------------------------------

    /// A home with runs pinned to two moments: `old` on 2026-01-10, `new` on 2026-04-20.
    fn retention_sandbox(
        evidence_days: Option<i64>,
    ) -> (Home, PathBuf, Project, Evidence, Evidence) {
        let (home, repo, project) = sandbox("evidence-ret-");
        let mut engineer_toml = "[engineer]\nid = \"ada-test\"\n".to_string();
        if let Some(days) = evidence_days {
            engineer_toml.push_str(&format!("\n[retention]\nevidence_days = {}\n", days));
        }
        util::atomic_write(&paths::engineer_config(), &engineer_toml, 0o600).unwrap();
        std::env::set_var("HARNESS_NOW", "2026-01-10T12:00:00Z");
        let old = shell(&project, "echo old").unwrap();
        std::env::set_var("HARNESS_NOW", "2026-04-20T12:00:00Z");
        let new = shell(&project, "echo new").unwrap();
        std::env::set_var("HARNESS_NOW", "");
        (home, repo, project, old, new)
    }

    fn day_names(project_id: Option<&str>) -> Vec<String> {
        expired(project_id)
            .unwrap()
            .into_iter()
            .map(|(day, _size)| day.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    fn at(moment: &str) {
        std::env::set_var("HARNESS_NOW", moment);
    }

    #[test]
    fn days_older_than_the_default_hundred_are_expired() {
        let (_home, _repo, _project, _old, _new) = retention_sandbox(None);
        at("2026-04-25T00:00:00Z");
        assert_eq!(day_names(None), vec!["2026-01-10"]);
        at("2026-04-15T00:00:00Z"); // 95 days after the old run: inside the 100-day floor
        assert!(day_names(None).is_empty());
        at("");
    }

    #[test]
    fn a_longer_retention_period_keeps_them() {
        let (_home, _repo, _project, _old, _new) = retention_sandbox(Some(365));
        at("2026-04-25T00:00:00Z");
        assert!(day_names(None).is_empty());
        at("2027-01-20T00:00:00Z");
        assert_eq!(day_names(None), vec!["2026-01-10"]);
        at("");
    }

    #[test]
    fn retention_never_drops_below_the_hundred_day_floor() {
        let (_home, _repo, _project, _old, _new) = retention_sandbox(Some(30));
        at("2026-03-01T00:00:00Z"); // 50 days after the old run
        assert!(day_names(None).is_empty());
        at("2026-04-15T00:00:00Z"); // 95 days: still inside the floor
        assert!(day_names(None).is_empty());
        at("2026-04-25T00:00:00Z");
        assert_eq!(day_names(None), vec!["2026-01-10"]);
        at("");
    }

    #[test]
    fn a_written_ninety_is_raised_to_one_hundred_and_keeps_a_95_day_old_run() {
        let (_home, _repo, _project, _old, _new) = retention_sandbox(Some(90));
        at("2026-04-15T00:00:00Z"); // 95 days after the old run
        assert!(
            day_names(None).is_empty(),
            "a config written as 90 is raised to 100"
        );
        at("2026-04-25T00:00:00Z"); // 105 days after the old run
        assert_eq!(day_names(None), vec!["2026-01-10"]);
        at("");
    }

    #[test]
    fn expired_reports_the_size_of_each_day() {
        let (_home, _repo, _project, _old, _new) = retention_sandbox(None);
        at("2026-04-25T00:00:00Z");
        let expired_days = expired(None).unwrap();
        assert_eq!(expired_days.len(), 1);
        let (day, size) = &expired_days[0];
        assert_eq!(*size, util::dir_size(day));
        assert!(*size > 0);
        // Deleting a transcript that its tool still has gives nothing back; one that is left here alone does, once.
        let sessions = day.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let theirs = paths::home().join("theirs.jsonl");
        std::fs::write(&theirs, "x".repeat(1000)).unwrap();
        std::fs::hard_link(&theirs, sessions.join("a.jsonl")).unwrap();
        std::fs::hard_link(&theirs, sessions.join("b.jsonl")).unwrap();
        assert_eq!(expired(None).unwrap()[0].1, *size);
        std::fs::remove_file(&theirs).unwrap();
        assert_eq!(expired(None).unwrap()[0].1, size + 1000);
        at("");
    }

    #[test]
    fn expired_can_be_limited_to_one_project() {
        let (_home, _repo, _project, _old, _new) = retention_sandbox(None);
        let other = paths::home()
            .join("evidence")
            .join("someone-else")
            .join("2026-01-01");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("x"), "x").unwrap();
        at("2026-04-25T00:00:00Z");
        assert_eq!(day_names(None), vec!["2026-01-10", "2026-01-01"]);
        assert_eq!(day_names(Some("demo")), vec!["2026-01-10"]);
        assert_eq!(day_names(Some("someone-else")), vec!["2026-01-01"]);
        at("");
    }

    #[test]
    fn purge_removes_only_expired_days_and_their_index_lines() {
        let (_home, _repo, project, old, new) = retention_sandbox(None);
        at("2026-04-25T00:00:00Z");
        let due = expired(None).unwrap();
        let freed = purge(&due).unwrap();
        assert_eq!(freed, due.iter().map(|(_day, size)| *size).sum::<u64>());
        assert!(!Path::new(old.path.as_deref().unwrap()).exists());
        assert!(Path::new(new.path.as_deref().unwrap()).is_dir());
        let left: Vec<String> = entries(&project, 0, "")
            .iter()
            .map(|e| e["id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(left, vec![new.id.clone()]);
        assert_eq!(load(&project, &new.id).unwrap().command, "echo new");
        assert!(load(&project, &old.id).is_err());
        at("");
    }

    #[test]
    fn purging_nothing_changes_nothing() {
        let (_home, _repo, project, _old, _new) = retention_sandbox(None);
        assert_eq!(purge(&[]).unwrap(), 0);
        assert_eq!(entries(&project, 0, "").len(), 2);
    }

    #[test]
    fn an_artifact_over_the_size_limit_is_listed_not_dropped() {
        let (_home, repo, project) = sandbox("evidence-limit-");
        let big = repo.join("huge.bin");
        let file = std::fs::File::create(&big).unwrap();
        file.set_len(ARTIFACT_FILE_LIMIT + 1).unwrap();
        drop(file);
        let meta = run_recorded(
            &project,
            &CommandSpec::Shell("true".into()),
            "",
            "",
            None,
            &["huge.bin", "missing.png"],
            false,
            None,
        )
        .unwrap();
        assert!(meta.artifacts.is_empty());
        let lost: Vec<(&str, &str)> = meta
            .artifacts_not_kept
            .iter()
            .map(|one| (one.path.as_str(), one.why.as_str()))
            .collect();
        assert_eq!(lost.len(), 2);
        assert_eq!(lost[0].0, "huge.bin");
        assert!(
            lost[0].1.contains("over the artifact size limit"),
            "{}",
            lost[0].1
        );
        assert_eq!(lost[1], ("missing.png", "no such file or directory"));
        let loaded = load(&project, &meta.id).unwrap();
        assert_eq!(loaded.artifacts_not_kept, meta.artifacts_not_kept);
        assert!(!Path::new(meta.path.as_deref().unwrap())
            .join("artifacts/huge.bin")
            .exists());
    }

    // --- declared artifacts (#265) -------------------------------------------------------------------

    /// Write `[evidence] artifacts = [...]` into the sandbox project's contract.
    fn declare_artifacts(repo: &Path, artifacts: &[&str]) {
        let list: Vec<String> = artifacts.iter().map(|one| format!("{one:?}")).collect();
        std::fs::write(
            repo.join(".harness/project.toml"),
            format!(
                "[project]\nid = \"demo\"\n\n[evidence]\nartifacts = [{}]\n",
                list.join(", ")
            ),
        )
        .unwrap();
    }

    fn keep_declared_run(project: &Project, command: &str) -> Result<Evidence> {
        run_recorded_declared(
            project,
            &CommandSpec::Shell(command.to_string()),
            "",
            "",
            None,
            &[],
            false,
            None,
            &[],
            None,
            &BTreeMap::new(),
        )
    }

    #[test]
    fn a_declared_artifact_written_during_a_gate_run_is_kept_without_being_named() {
        let (_home, repo, project) = sandbox("evidence-declared-");
        declare_artifacts(&repo, &["dist/**", "reports/report.html"]);
        let meta = keep_declared_run(
            &project,
            "mkdir -p dist reports && echo built > dist/app.js && echo report > reports/report.html && echo other > notes.txt",
        )
        .unwrap();
        assert_eq!(
            meta.artifacts,
            vec!["dist/app.js".to_string(), "reports/report.html".to_string()]
        );
        assert!(
            meta.artifacts_not_kept.is_empty(),
            "{:?}",
            meta.artifacts_not_kept
        );
        let kept = Path::new(meta.path.as_deref().unwrap()).join("artifacts");
        assert_eq!(
            std::fs::read_to_string(kept.join("dist/app.js")).unwrap(),
            "built\n"
        );
        assert_eq!(
            std::fs::read_to_string(kept.join("reports/report.html")).unwrap(),
            "report\n"
        );
        assert!(
            !kept.join("notes.txt").exists(),
            "a file outside the declaration is not kept"
        );
        let loaded = load(&project, &meta.id).unwrap();
        assert_eq!(loaded.artifacts, meta.artifacts);
    }

    #[test]
    fn a_declared_file_older_than_the_run_is_not_taken_for_its_artifact() {
        let (_home, repo, project) = sandbox("evidence-declared-old-");
        declare_artifacts(&repo, &["dist/**"]);
        std::fs::create_dir_all(repo.join("dist")).unwrap();
        let old = repo.join("dist/old.js");
        std::fs::write(&old, "before the run\n").unwrap();
        // Age the old file so its mtime is clearly before the run begins.
        let past = SystemTime::now() - Duration::from_secs(3600);
        File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(past)
            .unwrap();
        let meta = keep_declared_run(&project, "echo fresh > dist/fresh.js").unwrap();
        assert_eq!(meta.artifacts, vec!["dist/fresh.js".to_string()]);
        assert!(
            meta.artifacts_not_kept.is_empty(),
            "an old file is not listed as lost"
        );
        let kept = Path::new(meta.path.as_deref().unwrap()).join("artifacts");
        assert!(kept.join("dist/fresh.js").is_file());
        assert!(!kept.join("dist/old.js").exists());
    }

    #[test]
    fn a_declared_artifact_over_a_limit_is_listed_with_its_reason() {
        let (_home, repo, project) = sandbox("evidence-declared-limit-");
        declare_artifacts(&repo, &["dist/**"]);
        let big = repo.join("dist/huge.bin");
        std::fs::create_dir_all(big.parent().unwrap()).unwrap();
        let meta = keep_declared_run(
            &project,
            &format!("dd if=/dev/zero of='{}' bs=1 count=0 seek={} 2>/dev/null && echo ok > dist/small.txt", big.display(), ARTIFACT_FILE_LIMIT + 1),
        )
        .unwrap();
        assert_eq!(meta.artifacts, vec!["dist/small.txt".to_string()]);
        let lost: Vec<(&str, &str)> = meta
            .artifacts_not_kept
            .iter()
            .map(|one| (one.path.as_str(), one.why.as_str()))
            .collect();
        assert_eq!(lost.len(), 1, "{lost:?}");
        assert_eq!(lost[0].0, "dist/huge.bin");
        assert!(
            lost[0].1.contains("over the artifact size limit"),
            "{}",
            lost[0].1
        );
        let loaded = load(&project, &meta.id).unwrap();
        assert_eq!(loaded.artifacts_not_kept, meta.artifacts_not_kept);
        assert!(!Path::new(meta.path.as_deref().unwrap())
            .join("artifacts/dist/huge.bin")
            .exists());
    }

    #[test]
    fn declared_artifacts_over_the_run_limit_are_listed_with_their_reason() {
        let (_home, repo, project) = sandbox("evidence-declared-runlimit-");
        declare_artifacts(&repo, &["dist/**"]);
        // Five 60 MB files: each is under the 64 MB file limit, together they pass 256 MB.
        let mut command = String::from("mkdir -p dist && ");
        for index in 0..5 {
            command.push_str(&format!(
                "dd if=/dev/zero of=dist/part{index}.bin bs=1 count=0 seek={} 2>/dev/null; ",
                60 * 1024 * 1024
            ));
        }
        command.push_str("true");
        let meta = keep_declared_run(&project, &command).unwrap();
        assert_eq!(meta.artifacts.len(), 4, "{:?}", meta.artifacts);
        assert_eq!(
            meta.artifacts_not_kept.len(),
            1,
            "{:?}",
            meta.artifacts_not_kept
        );
        assert_eq!(meta.artifacts_not_kept[0].path, "dist/part4.bin");
        assert!(
            meta.artifacts_not_kept[0]
                .why
                .contains("over the per-run artifact limit"),
            "{}",
            meta.artifacts_not_kept[0].why
        );
    }

    #[test]
    fn a_declared_artifact_also_honours_exclusion_patterns_and_literal_directories() {
        let (_home, repo, project) = sandbox("evidence-declared-excl-");
        declare_artifacts(&repo, &["dist", "!dist/tmp/**"]);
        let meta = keep_declared_run(
            &project,
            "mkdir -p dist/tmp && echo a > dist/a.js && echo t > dist/tmp/scratch.js",
        )
        .unwrap();
        assert_eq!(meta.artifacts, vec!["dist/a.js".to_string()]);
        assert!(meta.artifacts_not_kept.is_empty());
    }

    #[test]
    fn a_run_that_does_not_declare_artifacts_keeps_none() {
        let (_home, repo, project) = sandbox("evidence-undeclared-");
        let meta = run_recorded(
            &project,
            &CommandSpec::Shell("mkdir -p dist && echo built > dist/app.js".into()),
            "",
            "",
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        assert!(meta.artifacts.is_empty());
        assert!(meta.artifacts_not_kept.is_empty());
        let _ = repo;
    }

    /// #458: a script the command names can live outside the repository, and the flag it holds is
    /// then the only input that decides what the run saw. The record keeps the commands inside it
    /// as exact argv, and two runs that differ only there are distinguishable.
    #[test]
    fn a_run_records_the_inner_argv_of_a_script_outside_the_repository() {
        let (home, _repo, project) = sandbox("evidence-inner-argv-");
        let script = home.dir.path().join("red-then-green-428.sh");
        let line = format!("sh {}", script.display());

        std::fs::write(
            &script,
            "#!/bin/sh\nprintf '1 passed; 2 failed unfixed\\n'\necho one -q\n",
        )
        .unwrap();
        let quiet = shell(&project, &line).unwrap();
        assert_eq!(
            quiet.argv,
            vec![
                vec![
                    "printf".to_string(),
                    "1 passed; 2 failed unfixed\\n".to_string()
                ],
                vec!["echo".to_string(), "one".to_string(), "-q".to_string()],
            ]
        );
        assert_eq!((quiet.exit_code, quiet.dirty), (0, Some(false)));
        let stored =
            std::fs::read_to_string(Path::new(quiet.path.as_deref().unwrap()).join("meta.json"))
                .unwrap();
        assert!(stored.contains("\"argv\""), "{stored}");

        // The same script name, the same outer command and the same commit, with only the inner
        // flag taken out: nothing in the record but `argv` tells the two apart.
        std::fs::write(
            &script,
            "#!/bin/sh\nprintf '1 passed; 2 failed unfixed\\n'\necho one\n",
        )
        .unwrap();
        let plain = shell(&project, &line).unwrap();
        assert_eq!(
            plain.argv,
            vec![
                vec![
                    "printf".to_string(),
                    "1 passed; 2 failed unfixed\\n".to_string()
                ],
                vec!["echo".to_string(), "one".to_string()],
            ]
        );
        assert_eq!(plain.command, quiet.command);
        assert_eq!(plain.head, quiet.head);
        assert_eq!(plain.dirty, quiet.dirty);
        assert_eq!(plain.exit_code, quiet.exit_code);
        assert_ne!(
            plain.argv, quiet.argv,
            "the records are distinguishable by argv"
        );
        assert_ne!(
            argv_text(&plain.argv.last().unwrap()),
            argv_text(&quiet.argv.last().unwrap())
        );
    }

    /// A command that spells its own words out carries nothing inside it: the record stores no
    /// `argv` key, and older records that have none read the same way.
    #[test]
    fn a_plain_command_stores_no_argv_and_an_older_record_reads_without_one() {
        let (_home, _repo, project) = sandbox("evidence-no-argv-");
        let plain = shell(&project, "echo hi").unwrap();
        assert!(plain.argv.is_empty(), "{:?}", plain.argv);
        let stored =
            std::fs::read_to_string(Path::new(plain.path.as_deref().unwrap()).join("meta.json"))
                .unwrap();
        assert!(
            !stored.contains("\"argv\""),
            "no argv key for an ordinary run: {stored}"
        );

        // A record written before the field existed: the same JSON minus `argv`, and that is what
        // an older `meta.json` is.
        let mut old: serde_json::Value = serde_json::from_str(&stored).unwrap();
        old.as_object_mut().unwrap().remove("argv");
        assert!(old.get("argv").is_none());
        let loaded: Evidence = serde_json::from_value(old).unwrap();
        assert!(loaded.argv.is_empty());
        assert_eq!(loaded.command, plain.command);
        assert_eq!(loaded.id, plain.id);
    }

    /// A make target is read where the makefile is, and its recipe's commands are kept as argv.
    #[test]
    fn a_make_target_keeps_the_commands_its_recipe_runs() {
        let (_home, repo, project) = sandbox("evidence-make-argv-");
        std::fs::write(repo.join("Makefile"), "check:\n\techo one -q\n").unwrap();
        testutil::git(&repo, &["git", "add", "-A"]);
        testutil::git(
            &repo,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "-m",
                "add a makefile",
            ],
        );
        let meta = shell(&project, "make check").unwrap();
        assert_eq!(meta.exit_code, 0);
        assert_eq!(
            meta.argv,
            vec![vec![
                "echo".to_string(),
                "one".to_string(),
                "-q".to_string()
            ]]
        );
    }

    /// A shell line carried inside a script — the `sh -c 'cd rust && cargo test -q'` a script so
    /// often holds — is flattened to the commands it carries, rather than kept as the carrier or
    /// dropped.
    #[test]
    fn a_shell_line_inside_a_script_is_flattened_to_the_commands_it_carries() {
        let (home, _repo, project) = sandbox("evidence-inner-sh-");
        let script = home.dir.path().join("wrapped.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\nsh -c 'echo one -q; echo two' 2>/dev/null\n",
        )
        .unwrap();
        let meta = shell(&project, &format!("sh {}", script.display())).unwrap();
        assert_eq!(meta.exit_code, 0);
        assert_eq!(
            meta.argv,
            vec![
                vec!["echo".to_string(), "one".to_string(), "-q".to_string()],
                vec!["echo".to_string(), "two".to_string()],
            ],
            "{:?}",
            meta.argv
        );
    }
}
