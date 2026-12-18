//! The Rust half of the golden corpus: the normalizer, the scratch world, and the case runner.
//!
//! The Python recorder (`tests/golden/record.py`) is the other half. The normalization rules and
//! the shape of a step must stay the same on both sides; `normalize_samples.json` pins the
//! normalizer together, and every case is compared by running both.

use regex::Regex;
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

pub const BASE_TIME: &str = "2026-12-18T10:00:00Z";
pub const GIT_DATES: &str = "2026-12-18T10:00:00+00:00";
pub const SAMPLE_ROOT: &str = "/h/golden-root";
pub const SAMPLE_REPO: &str = "/h/golden-repo";

pub fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
}

/// The checkout the harness lives in, which a few commands print (`harness doctor` names its
/// launcher). The recorder normalizes it away the same way.
pub fn repo_dir() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(|root| root.to_string_lossy().into_owned())
        .unwrap_or_default()
}

// --- normalization ---------------------------------------------------------------------------

/// The rules that make one run of the oracle comparable with another: paths first, then the
/// identifiers whose tail is random, then measurements. Everything else compares byte for byte —
/// the point of the corpus is to catch wording differences.
pub fn normalize(text: &str, root: &str, repo: &str) -> String {
    let root_real = realpath_or_self(root);
    let repo_real = realpath_or_self(repo);
    let mut substitutions: Vec<(&str, &str)> = vec![
        (root, "<ROOT>"),
        (&root_real, "<ROOT>"),
        (repo, "<REPO>"),
        (&repo_real, "<REPO>"),
    ];
    substitutions.sort_by_key(|(path, _tag)| std::cmp::Reverse(path.len()));
    let mut out = text.to_string();
    for (path, tag) in &substitutions {
        if !path.is_empty() {
            out = out.replace(path, tag);
        }
    }
    out = regex(r"(^|[^A-Za-z0-9])([A-Z]{1,2})-[0-9]{8}-[0-9a-f]{6}(?![0-9a-f])")
        .replace_all(&out, "$1<ID:$2>")
        .into_owned();
    out = regex(r"@[0-9a-f]{8}(?![0-9a-f])")
        .replace_all(&out, "@<PLACE>")
        .into_owned();
    out = regex(r"#[0-9a-f]{10}(?![0-9a-f])")
        .replace_all(&out, "#<FP>")
        .into_owned();
    out = regex(r"(?<![\d.])\d+\.\d+s(?![\d])")
        .replace_all(&out, "<DUR>")
        .into_owned();
    out = regex(r#"("duration_s": )\d+\.\d+"#)
        .replace_all(&out, "${1}<DUR>")
        .into_owned();
    // The commit hashes of harness's own record commits cover randomly named evidence ids, so the
    // hash itself cannot be reproducible. Code commits (pinned dates, fixed seat) stay verbatim.
    out = regex(r"\([0-9a-f]{10}\)")
        .replace_all(&out, "(<SHA>)")
        .into_owned();
    out = regex(r"(?<![\d.])\d+\.\d+ GB\b")
        .replace_all(&out, "<GB>")
        .into_owned();
    out = regex(r"\bharness \d+\.\d+\.\d+\b")
        .replace_all(&out, "harness <VER>")
        .into_owned();
    out = regex(r"\bPython \d+\.\d+\.\d+\b")
        .replace_all(&out, "Python <VER>")
        .into_owned();
    out
}

/// The normalizer's patterns carry look-around, so they need fancy-regex, as the harness's own
/// rule patterns do.
fn regex(pattern: &str) -> fancy_regex::Regex {
    fancy_regex::Regex::new(pattern).expect("a static normalizer pattern")
}

fn realpath_or_self(path: &str) -> String {
    fs::canonicalize(path)
        .map(|resolved| resolved.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string())
}

// --- the scratch world -----------------------------------------------------------------------

static SEQUENCE: AtomicUsize = AtomicUsize::new(0);

fn unique(prefix: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "{}-{}-{}",
        prefix,
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ))
}

pub struct World {
    pub root: PathBuf,
    /// Whether ending the World removes its tree. The template builder borrows a World for its
    /// environment; that one must leave the tree behind.
    remove_on_drop: bool,
}

/// Where a case runs. A fixed seat, not a fresh temp name: harness ties grants to where a
/// repository lives (`demo@<digest of the path>` lands in its records) and the commit hashes of
/// its own commits cover those records, so the replay must see the same paths the recorder saw.
/// The recorder (`tests/golden/record.py`) uses the same seat; never run both at once.
pub fn seat(case_id: &str) -> PathBuf {
    PathBuf::from("/tmp/harness-golden").join(case_id.replace('/', "__"))
}

impl World {
    /// A fresh copy of the template at the case's seat: same commits, same engineer, same path.
    pub fn from_template(template: &Path, case_id: &str) -> World {
        let root = seat(case_id);
        let _ = fs::remove_dir_all(&root);
        copy_dir(template, &root);
        // The template's git config points at the template's bare remote; point it here instead.
        let config = root.join("proj/.git/config");
        let text = fs::read_to_string(&config).unwrap();
        let template = template.to_string_lossy().into_owned();
        let here = root.to_string_lossy().into_owned();
        fs::write(&config, text.replace(&template, &here)).unwrap();
        World {
            root,
            remove_on_drop: true,
        }
    }

    pub fn proj(&self) -> PathBuf {
        self.root.join("proj")
    }

    /// The environment every step runs in: minimal, pinned, nothing inherited.
    pub fn command(&self, program: &str, now: &str) -> Command {
        let mut command = Command::new(program);
        command.current_dir(self.proj());
        command.env_clear();
        command.env("PATH", "/usr/bin:/bin");
        command.env("HOME", self.root.join("user-home"));
        command.env("LANG", "en_US.UTF-8");
        command.env("TZ", "UTC");
        command.env("TMPDIR", self.root.join("tmp"));
        command.env("HARNESS_HOME", self.root.join("engineer"));
        command.env("HARNESS_NOW", now);
        command.env("GIT_CONFIG_NOSYSTEM", "1");
        command.env("GIT_CONFIG_GLOBAL", "/dev/null");
        command.env("GIT_TERMINAL_PROMPT", "0");
        command.env("GIT_AUTHOR_NAME", "Test");
        command.env("GIT_AUTHOR_EMAIL", "test@example.invalid");
        command.env("GIT_COMMITTER_NAME", "Test");
        command.env("GIT_COMMITTER_EMAIL", "test@example.invalid");
        command.env("GIT_AUTHOR_DATE", GIT_DATES);
        command.env("GIT_COMMITTER_DATE", GIT_DATES);
        command
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if self.remove_on_drop {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

/// One scratch world, built with the real commands (git and the harness binary), copied per case.
pub struct Template(PathBuf);

impl Template {
    pub fn build(bin: &str) -> Template {
        let base = unique("harness-golden-template");
        for name in ["home", "user-home", "tmp"] {
            fs::create_dir_all(base.join(name)).unwrap();
        }
        let world = World {
            root: base.clone(),
            remove_on_drop: false,
        };
        // The World's steps run with cwd = <base>/proj; it must exist before anything is spawned.
        fs::create_dir_all(base.join("proj")).unwrap();
        let git = |cwd: &Path, args: &[&str]| {
            let status = world
                .command("git", BASE_TIME)
                .current_dir(cwd)
                .args(args)
                .status()
                .expect("run git");
            assert!(status.success(), "git {:?} failed", args);
        };
        let engineer = world
            .command(bin, BASE_TIME)
            .args([
                "setup",
                "--name",
                "Ada",
                "--role",
                "backend engineer",
                "--id",
                "ada-test",
            ])
            .output()
            .expect("run the harness binary");
        if !engineer.status.success() {
            eprintln!(
                "the harness binary could not create the engineer home (exit {:?}): {}",
                engineer.status.code(),
                String::from_utf8_lossy(&engineer.stderr)
            );
        }
        // The channels line is what lets a step speak as the human (`HARNESS_HUMAN_CHANNEL=test`).
        // When the binary is still a stub there is no engineer.toml; create the home so the file
        // exists anyway and every case fails on its own merits.
        fs::create_dir_all(base.join("engineer")).unwrap();
        append(
            base.join("engineer/engineer.toml"),
            "\n[auth]\nchannels = [\"test\"]\n",
        );
        git(&base.join("proj"), &["init", "-q", "-b", "main", "."]);
        fs::write(base.join("proj/app.txt"), "hello\n").unwrap();
        git(&base.join("proj"), &["add", "-A"]);
        git(&base.join("proj"), &["commit", "-q", "-m", "initial"]);
        git(&base, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
        git(
            &base.join("proj"),
            &[
                "remote",
                "add",
                "origin",
                &base.join("remote.git").to_string_lossy(),
            ],
        );
        git(&base.join("proj"), &["push", "-q", "-u", "origin", "main"]);
        Template(base)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Template {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn append(path: PathBuf, text: &str) {
    let mut handle = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    handle.write_all(text.as_bytes()).unwrap();
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

// --- running a case --------------------------------------------------------------------------

pub struct Case {
    pub id: String,
    pub raw: Value,
}

struct Outcome {
    exit: Option<i32>,
    out: String,
    err: String,
}

/// Runs one case in a fresh world and returns its normalized results, or a message saying what
/// could not even be attempted (a step nobody knows, an `after` file that is not there).
pub fn run_case(template: &Path, bin: &str, case: &Case) -> Result<(Vec<Value>, Value), String> {
    let world = World::from_template(template, &case.id);
    let root = world.root.to_string_lossy().into_owned();
    let mut variables: Vec<(String, String)> = Vec::new();
    for command in case
        .raw
        .get("setup")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let script = command.as_str().ok_or("a setup entry must be a string")?;
        run_step(
            &world,
            bin,
            "sh",
            &Value::String(script.to_string()),
            &mut variables,
            BASE_TIME,
        )?;
    }
    let mut expect: Vec<Value> = Vec::new();
    let mut now = case
        .raw
        .get("now")
        .and_then(Value::as_str)
        .unwrap_or(BASE_TIME)
        .to_string();
    for (index, step) in case
        .raw
        .get("steps")
        .and_then(Value::as_array)
        .expect("steps")
        .iter()
        .enumerate()
    {
        if let Some(later) = step.get("now").and_then(Value::as_str) {
            now = later.to_string();
        }
        let kind = if step.get("argv").is_some() {
            "argv"
        } else if step.get("hook").is_some() {
            "hook"
        } else if step.get("sh").is_some() {
            "sh"
        } else {
            return Err(format!("step {} has none of: argv, hook, sh", index));
        };
        if let Some(outcome) = run_step(&world, bin, kind, step, &mut variables, &now)? {
            if let Some(captures) = step.get("capture").and_then(Value::as_object) {
                for (name, spec) in captures {
                    capture(&mut variables, name, spec.as_str().unwrap_or(""), &outcome);
                }
            }
            expect.push(serde_json::json!({
                "step": index,
                "exit": outcome.exit,
                "out": normalize(&outcome.out, &root, &repo_dir()),
                "err": normalize(&outcome.err, &root, &repo_dir()),
            }));
        }
    }
    let mut after = serde_json::Map::new();
    for path in case
        .raw
        .get("after")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let path = path
            .as_str()
            .expect("after entries are strings")
            .to_string();
        let content = read_after(&world, &path)?;
        after.insert(
            path.clone(),
            Value::String(normalize(&content, &root, &repo_dir())),
        );
    }
    Ok((expect, Value::Object(after)))
}

fn run_step(
    world: &World,
    bin: &str,
    kind: &str,
    step: &Value,
    variables: &mut Vec<(String, String)>,
    now: &str,
) -> Result<Option<Outcome>, String> {
    let substitute = |text: &str| {
        let mut out = text.to_string();
        for (name, value) in variables.iter() {
            out = out.replace(&format!("${}", name), value);
        }
        out.replace("$ROOT", &world.root.to_string_lossy())
    };
    let mut command = match kind {
        "sh" => {
            // A `sh` step moves the repository on; its output is nobody's business, so None.
            let script = step
                .get("sh")
                .and_then(Value::as_str)
                .ok_or("a sh step needs a string")?;
            let script = substitute(script);
            let mut command = world.command("/bin/sh", now);
            command.arg("-c").arg(script);
            apply_env(&mut command, step, &substitute);
            command.stdout(Stdio::null()).stderr(Stdio::null());
            command.output().map_err(|e| format!("spawn: {}", e))?;
            return Ok(None);
        }
        "argv" => {
            let mut command = world.command(bin, now);
            for word in step.get("argv").and_then(Value::as_array).expect("argv") {
                command.arg(substitute(word.as_str().expect("argv words are strings")));
            }
            command
        }
        "hook" => {
            let event = step
                .get("hook")
                .and_then(Value::as_str)
                .expect("hook event");
            let agent = step
                .get("agent")
                .and_then(Value::as_str)
                .unwrap_or("claude");
            let stdin = match step.get("stdin") {
                Some(Value::String(raw)) => substitute(raw),
                other => {
                    let mut payload = other.cloned().unwrap_or(Value::Object(Default::default()));
                    if let Some(object) = payload.as_object_mut() {
                        object
                            .entry("session_id")
                            .or_insert_with(|| Value::String("S1".into()));
                        object.entry("cwd").or_insert_with(|| {
                            Value::String(world.proj().to_string_lossy().into_owned())
                        });
                    }
                    substitute_payload(&payload, variables, world).to_string()
                }
            };
            let mut command = world.command(bin, now);
            command.args(["hook", event, "--agent", agent]);
            apply_env(&mut command, step, &substitute);
            return spawn_with_stdin(&mut command, &stdin).map(Some);
        }
        other => return Err(format!("unknown step kind {}", other)),
    };
    apply_env(&mut command, step, &substitute);
    match step.get("stdin") {
        Some(Value::String(stdin)) => spawn_with_stdin(&mut command, &substitute(stdin)).map(Some),
        _ => {
            command.stdout(Stdio::piped());
            command.stderr(Stdio::piped());
            let output = command.output().map_err(|e| format!("spawn: {}", e))?;
            Ok(Some(finish(output)))
        }
    }
}

fn apply_env(command: &mut Command, step: &Value, substitute: &dyn Fn(&str) -> String) {
    command.envs(
        step.get("env")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| value.as_str().map(|text| (key.clone(), substitute(text)))),
    );
}

/// Spawns a command with its stdin fed, waits for it, and records the outcome.
/// (A step's output is compared only for argv and hook steps; `run_step` returns it either way and
/// the caller decides.)
fn spawn_with_stdin(command: &mut Command, stdin: &str) -> Result<Outcome, String> {
    command.stdin(Stdio::piped());
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());
    let mut child: Child = command.spawn().map_err(|e| format!("spawn: {}", e))?;
    child
        .stdin
        .take()
        .expect("stdin was piped")
        .write_all(stdin.as_bytes())
        .map_err(|e| format!("write stdin: {}", e))?;
    Ok(finish(child.wait_with_output().expect("wait for the step")))
}

fn substitute_payload(payload: &Value, variables: &[(String, String)], world: &World) -> Value {
    match payload {
        Value::String(text) => {
            let mut out = text.clone();
            for (name, value) in variables {
                out = out.replace(&format!("${}", name), value);
            }
            Value::String(out.replace("$ROOT", &world.root.to_string_lossy()))
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| substitute_payload(item, variables, world))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), substitute_payload(value, variables, world)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn finish(output: std::process::Output) -> Outcome {
    Outcome {
        exit: output.status.code(),
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        err: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// Values a later step needs: `{"R": "err:R-…"}` names the request id the refusal printed.
fn capture(variables: &mut Vec<(String, String)>, name: &str, spec: &str, outcome: &Outcome) {
    let (source, pattern) = match spec.split_once(':') {
        Some((head, rest)) if head == "out" || head == "err" => (head, rest),
        _ => ("out", spec),
    };
    let text = if source == "out" {
        &outcome.out
    } else {
        &outcome.err
    };
    let Some(regex) = Regex::new(pattern).ok() else {
        return;
    };
    let Some(found) = regex.captures(text) else {
        return;
    };
    let value = if regex.captures_len() > 1 {
        found.get(1)
    } else {
        found.get(0)
    }
    .expect("a capture group or the whole match")
    .as_str()
    .to_string();
    variables.retain(|(existing, _)| existing != name);
    variables.push((name.to_string(), value));
}

/// The content a path — or a glob with one `*` in it — names once every step has run. `$HOME/…` is
/// the scratch engineer home, `$ROOT/…` the scratch root, anything else is in the project.
fn read_after(world: &World, path: &str) -> Result<String, String> {
    let anchored = if let Some(rest) = path.strip_prefix("$HOME/") {
        world.root.join("engineer").join(rest)
    } else if let Some(rest) = path.strip_prefix("$ROOT/") {
        world.root.join(rest)
    } else {
        world.proj().join(path)
    };
    let mut matches: Vec<PathBuf> = Vec::new();
    glob_one(&anchored.to_string_lossy(), &mut matches);
    if matches.len() != 1 {
        return Err(format!(
            "after {:?} matches {} files, want exactly 1",
            path,
            matches.len()
        ));
    }
    fs::read_to_string(matches.remove(0)).map_err(|e| format!("after {:?}: {}", path, e))
}

/// Matches a path pattern with at most one `*` per segment, one level at a time.
fn glob_one(pattern: &str, out: &mut Vec<PathBuf>) {
    if !pattern.contains('*') {
        if Path::new(pattern).is_file() {
            out.push(PathBuf::from(pattern));
        }
        return;
    }
    let (head, tail) = match pattern.rfind('/') {
        Some(index) => (&pattern[..index], &pattern[index + 1..]),
        None => ("", pattern),
    };
    let base = if head.is_empty() {
        PathBuf::from(".")
    } else {
        PathBuf::from(head)
    };
    if head.contains('*') {
        let mut directories: Vec<PathBuf> = Vec::new();
        glob_one(head, &mut directories);
        for directory in directories {
            match_segment(&directory, tail, out);
        }
    } else {
        match_segment(&base, tail, out);
    }
}

fn match_segment(base: &Path, tail: &str, out: &mut Vec<PathBuf>) {
    let (prefix, suffix) = match tail.split_once('*') {
        Some((before, after)) => (before, after),
        None => {
            let full = base.join(tail);
            if full.is_file() {
                out.push(full);
            }
            return;
        }
    };
    let Ok(entries) = fs::read_dir(base) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.len() >= prefix.len() + suffix.len()
            && name.starts_with(prefix)
            && name.ends_with(suffix)
        {
            let full = base.join(&name);
            if full.is_file() {
                out.push(full);
            }
        }
    }
}

// --- loading and comparing -------------------------------------------------------------------

pub fn load_area(area: &str) -> (Vec<Case>, serde_json::Map<String, Value>) {
    let read = |sub: &str| -> String {
        let path = golden_dir().join(sub).join(format!("{}.json", area));
        fs::read_to_string(&path).unwrap_or_else(|e| {
            panic!(
                "cannot read {}: {} (run the recorder first)",
                path.display(),
                e
            )
        })
    };
    let parsed = |text: String, what: &str| -> Value {
        serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("cannot parse the {} for {}: {}", what, area, e))
    };
    let cases = parsed(read("cases"), "cases");
    let expected = parsed(read("expected"), "expected results");
    let list = cases
        .get("cases")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|raw| Case {
                    id: raw["id"].as_str().unwrap_or("").to_string(),
                    raw: raw.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    let expected = expected
        .get("cases")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    (list, expected)
}

/// A compact diff: the lines around the first difference, expected against actual.
pub fn diff(field: &str, expected: &str, actual: &str) -> String {
    let expected_lines: Vec<&str> = expected.lines().collect();
    let actual_lines: Vec<&str> = actual.lines().collect();
    let mut first = 0;
    while first < expected_lines.len()
        && first < actual_lines.len()
        && expected_lines[first] == actual_lines[first]
    {
        first += 1;
    }
    let mut out = Vec::new();
    for at in first..first + 3 {
        let expected_line = expected_lines
            .get(at)
            .copied()
            .unwrap_or("<end of expected>");
        let actual_line = actual_lines.get(at).copied().unwrap_or("<end of actual>");
        let mark = if expected_line == actual_line {
            ' '
        } else {
            '!'
        };
        out.push(format!("{} {} | expected | {}", mark, field, expected_line));
        out.push(format!("{} {} | actual   | {}", mark, field, actual_line));
    }
    if expected_lines == actual_lines {
        out.insert(0, format!("  {} differs only outside whole lines", field));
    }
    out.join("\n")
}

/// Compares one recorded expectation with a freshly produced one; Ok when they agree.
pub fn compare(step_kind: &str, want: &Value, got: &Value) -> Result<(), String> {
    let mut problems: Vec<String> = Vec::new();
    for field in ["exit", "out", "err"] {
        let expected = want.get(field).cloned().unwrap_or(Value::Null);
        let actual = got.get(field).cloned().unwrap_or(Value::Null);
        if expected != actual {
            match (
                expected.as_str(),
                actual.as_str(),
                expected.as_i64(),
                actual.as_i64(),
            ) {
                (Some(expected), Some(actual), _, _) => {
                    problems.push(diff(field, expected, actual))
                }
                (_, _, Some(expected), Some(actual)) => problems.push(format!(
                    "  exit differs: expected {}, actual {}",
                    expected, actual
                )),
                _ => problems.push(format!(
                    "  {} differs: expected {:?}, actual {:?}",
                    field,
                    want.get(field),
                    got.get(field)
                )),
            }
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("  [{}] {}", step_kind, problems.join("\n  ")))
    }
}
