//! Wiring the engineer into agent tools.
//!
//! An integration is a list of small, idempotent, reversible actions on files the tool reads: hook
//! entries merged into its settings (never touching entries that belong to someone else), an
//! instruction block between two markers, a link to the harness skill. Each tool states honestly how
//! far the wiring goes — `enforced` means the hooks are installed and exercised end to end by this
//! project, and a tool is never called enforced for hooks harness does not actually switch on.
//!
//! Wiring is per machine, once: the hook command a tool's settings name carries no engineer and no
//! repository (`harness hook <event>` resolves the engineer on every invocation), so `integrate`
//! needs no repository. Everything here merges, never replaces: a settings file is read immediately
//! before it is written, a backup is kept beside it, and a file harness cannot read is left as it is.
use std::collections::BTreeMap;
use std::fs;
#[cfg(test)]
use std::os::unix::fs::symlink;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Map, Value};

use crate::auth;
use crate::bail;
use crate::config;
use crate::data;
use crate::journal;
use crate::machine;
use crate::paths::{self, Project};
use crate::util::{self, HarnessError, Result};

pub const SCOPES: [&str; 3] = ["user", "project", "local"];
pub const BLOCK_BEGIN: &str = "<!-- harness:begin -->";
pub const BLOCK_END: &str = "<!-- harness:end -->";
pub const EXCLUDE_BEGIN: &str = "# harness:begin";
pub const EXCLUDE_END: &str = "# harness:end";
pub(crate) const SKILL: &str = "harness";

/// The levels a tool's wiring can be at, in the order `--list` shows them.
pub const LEVELS: [(&str, &str); 7] = [
    ("enforced", "hooks installed and exercised end to end"),
    (
        "documented",
        "hooks installed from the tool's published contract; not exercised end to end here",
    ),
    ("experimental", "a plausible route, not verified"),
    (
        "contract",
        "instructions and skill only; nothing enforces them — pair with `harness drive`",
    ),
    (
        "bridge",
        "state is exchanged through the tool's own CLI or API",
    ),
    (
        "coexist",
        "nothing to install; harness stays out of its way",
    ),
    ("channel", "a way to reach the human"),
];

fn block_regex() -> &'static Regex {
    static BLOCK: OnceLock<Regex> = OnceLock::new();
    BLOCK.get_or_init(|| {
        Regex::new(&format!(
            "(?s){}.*?{}",
            regex::escape(BLOCK_BEGIN),
            regex::escape(BLOCK_END)
        ))
        .expect("block pattern")
    })
}

fn exclude_regex() -> &'static Regex {
    static BLOCK: OnceLock<Regex> = OnceLock::new();
    BLOCK.get_or_init(|| {
        Regex::new(&format!(
            "(?s){}.*?{}",
            regex::escape(EXCLUDE_BEGIN),
            regex::escape(EXCLUDE_END)
        ))
        .expect("exclude pattern")
    })
}

fn ours_regex() -> &'static Regex {
    static OURS: OnceLock<Regex> = OnceLock::new();
    OURS.get_or_init(|| {
        Regex::new(r#"harness["']?\s+hook\s+[a-z-]+\s+--agent\s+[a-z]+"#).expect("ours pattern")
    })
}

fn indent_regex() -> &'static Regex {
    static INDENT: OnceLock<Regex> = OnceLock::new();
    INDENT.get_or_init(|| Regex::new(r#"(?m)^([ \t]+)""#).expect("indent pattern"))
}

fn own_import_regex() -> &'static Regex {
    static IMPORT: OnceLock<Regex> = OnceLock::new();
    IMPORT
        .get_or_init(|| Regex::new(r"(?m)^@(?:\./)?AGENTS\.md[ \t]*\r?$").expect("import pattern"))
}

// --- shared pieces -----------------------------------------------------------------------

/// The command that starts this harness: the running binary, by absolute path.
///
/// Never the entry on PATH first: which entry that is depends on the shell that asks, and a hook
/// command that changes with the shell makes a wired tool look out of date every time PATH does.
/// A binary that does not name `harness` (a test runner's `harness-<hash>`) is not a launcher a
/// hook could name: the entries harness writes are recognised by a command that says `harness`.
pub fn launcher() -> String {
    if let Ok(exe) = std::env::current_exe() {
        let exe = util::realpath(&exe);
        if exe.file_name().and_then(|name| name.to_str()) == Some("harness") && is_executable(&exe)
        {
            return exe.to_string_lossy().into_owned();
        }
    }
    which("harness")
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn which(program: &str) -> Option<PathBuf> {
    if program.contains('/') {
        let path = PathBuf::from(program);
        return is_executable(&path).then_some(path);
    }
    let search = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&search) {
        let dir = if dir.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            dir
        };
        let candidate = dir.join(program);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// `shlex.quote`: a word the shell takes as it is, or a single-quoted one.
fn shell_quote(text: &str) -> String {
    let safe = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
    if safe {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// The hook command line for one tool's settings file, as that tool stores it.
///
/// A shared file cannot name a path on someone's machine, and it must be silent where harness is
/// not installed: at project scope the line guards itself on `command -v`.
pub fn hook_command(event: &str, agent: &str, scope: &str) -> String {
    let tail = format!("hook {event} --agent {agent}");
    if scope == "project" {
        return format!("if command -v harness >/dev/null 2>&1; then harness {tail}; fi");
    }
    let path = launcher();
    if path.is_empty() {
        return format!("harness {tail}");
    }
    format!("{} {}", shell_quote(&path), tail)
}

pub fn contract_text() -> String {
    data::CONTRACT.trim().to_string()
}

pub fn contract_block() -> String {
    format!("{BLOCK_BEGIN}\n{}\n{BLOCK_END}", contract_text())
}

/// The indentation a JSON file already uses, so a rewrite changes only what it must.
enum Indent {
    Spaces(usize),
    Tab,
}

fn indent_of(text: &str) -> Indent {
    match indent_regex().captures(text) {
        Some(found) => {
            let raw = &found[1];
            if raw.contains('\t') {
                Indent::Tab
            } else {
                Indent::Spaces(raw.chars().count().max(1))
            }
        }
        None => Indent::Spaces(2),
    }
}

/// `json.dumps(data, indent=…, ensure_ascii=False)`: the writer for a tool's settings file.
fn dump_json(value: &Value, unit: &Indent) -> String {
    fn write(
        value: &Value,
        depth: usize,
        unit: &Indent,
        pad: &dyn Fn(usize) -> String,
        out: &mut String,
    ) {
        match value {
            Value::Object(map) if !map.is_empty() => {
                out.push_str("{\n");
                for (index, (key, item)) in map.iter().enumerate() {
                    if index > 0 {
                        out.push_str(",\n");
                    }
                    out.push_str(&pad(depth + 1));
                    out.push_str(&dump_string(key));
                    out.push_str(": ");
                    write(item, depth + 1, unit, pad, out);
                }
                out.push('\n');
                out.push_str(&pad(depth));
                out.push('}');
            }
            Value::Array(items) if !items.is_empty() => {
                out.push_str("[\n");
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push_str(",\n");
                    }
                    out.push_str(&pad(depth + 1));
                    write(item, depth + 1, unit, pad, out);
                }
                out.push('\n');
                out.push_str(&pad(depth));
                out.push(']');
            }
            Value::String(text) => out.push_str(&dump_string(text)),
            Value::Bool(true) => out.push_str("true"),
            Value::Bool(false) => out.push_str("false"),
            Value::Null => out.push_str("null"),
            Value::Number(number) => out.push_str(&number.to_string()),
            Value::Object(_) => out.push_str("{}"),
            Value::Array(_) => out.push_str("[]"),
        }
    }
    let pad = |depth: usize| -> String {
        match unit {
            Indent::Spaces(n) => " ".repeat(n * depth),
            Indent::Tab => "\t".repeat(depth),
        }
    };
    let mut out = String::new();
    write(value, 0, unit, &pad, &mut out);
    out
}

/// A string as Python's `json.dumps` writes it with `ensure_ascii=False`.
fn dump_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn short(path: &Path) -> String {
    let text = path.to_string_lossy();
    let prefix = format!("{}/", paths::user_home().display());
    match text.strip_prefix(&prefix) {
        Some(rest) => format!("~/{rest}"),
        None => text.into_owned(),
    }
}

/// The file's text with its line endings as they are; `None` when there is no file.
///
/// A file that is there but cannot be read is never taken for an empty one: writing "into" it
/// would replace everything it holds.
fn read_exact(path: &Path) -> Result<Option<String>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(HarnessError::new(format!(
                "cannot read {} ({}); harness will not overwrite it",
                short(path),
                error
            )))
        }
    };
    String::from_utf8(bytes).map(Some).map_err(|_| {
        HarnessError::new(format!(
            "{} is not UTF-8 text; harness will not rewrite it",
            short(path)
        ))
    })
}

/// Why harness could not write `path`, found before anything is written; empty when it can.
///
/// A file that was made read-only, or belongs to someone else, was left that way on purpose. A
/// rewrite also needs the directory: the new text goes into a temporary file next to the old one.
fn obstacle(path: &Path, check_file: bool) -> String {
    if check_file && path.exists() {
        if let Ok(meta) = fs::metadata(path) {
            if meta.permissions().readonly() {
                return format!(
                    "{} is read-only; harness leaves it as it is (make it writable, then run this again)",
                    short(path)
                );
            }
        }
    }
    let mut directory = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    while !directory.exists() {
        match directory.parent() {
            Some(parent) if parent != directory => directory = parent.to_path_buf(),
            _ => break,
        }
    }
    let writable = fs::metadata(&directory)
        .map(|meta| !meta.permissions().readonly())
        .unwrap_or(false);
    if !writable {
        return format!(
            "harness cannot write in {} (permission denied); it leaves {} as it is",
            short(&directory),
            short(path)
        );
    }
    String::new()
}

fn require_writable(path: &Path) -> Result<()> {
    let problem = obstacle(path, true);
    if problem.is_empty() {
        Ok(())
    } else {
        Err(HarnessError::new(problem))
    }
}

fn mode_of(path: &Path) -> u32 {
    fs::metadata(path)
        .map(|meta| meta.permissions().mode() & 0o777)
        .unwrap_or(util::DEFAULT_MODE)
}

fn newline_of(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

fn without_last_newline(text: &str) -> &str {
    if let Some(rest) = text.strip_suffix("\r\n") {
        return rest;
    }
    text.strip_suffix('\n').unwrap_or(text)
}

fn without_first_newline(text: &str) -> &str {
    if let Some(rest) = text.strip_prefix("\r\n") {
        return rest;
    }
    text.strip_prefix('\n').unwrap_or(text)
}

fn remove_if_empty(directories: &[PathBuf]) {
    for directory in directories {
        if fs::remove_dir(directory).is_err() {
            return;
        }
    }
}

/// The empty directories from `directory` up to `keep`, which stays however empty.
fn remove_empty_dirs(directory: &Path, keep: &Path) {
    let mut chain = Vec::new();
    let mut current = directory.to_path_buf();
    while current != keep && current.starts_with(keep) {
        chain.push(current.clone());
        match current.parent() {
            Some(parent) => current = parent.to_path_buf(),
            None => break,
        }
    }
    remove_if_empty(&chain);
}

fn parse_json_file(path: &Path, text: &str) -> Result<Map<String, Value>> {
    let trimmed = text.trim();
    let value: Value = if trimmed.is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(trimmed).map_err(|error| {
            HarnessError::new(format!(
                "{} is not valid JSON ({}); fix it, harness will not overwrite it",
                path.display(),
                error
            ))
        })?
    };
    match value {
        Value::Object(map) => Ok(map),
        _ => bail!(
            "{} does not hold a JSON object; harness will not overwrite it",
            path.display()
        ),
    }
}

/// Is this hook entry harness's? The command decides: the shell line the other tools store, or the
/// process hook's command joined with its `args`.
fn is_ours(hook: &Value) -> bool {
    let Some(map) = hook.as_object() else {
        return false;
    };
    let mut effective = map
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if let Some(args) = map.get("args").and_then(Value::as_array) {
        let joined: Vec<&str> = args.iter().filter_map(Value::as_str).collect();
        if !joined.is_empty() {
            if !effective.is_empty() {
                effective.push(' ');
            }
            effective.push_str(&joined.join(" "));
        }
    }
    ours_regex().is_match(&effective)
}

// --- the actions -------------------------------------------------------------------------

/// What identifies one of our hook entries when comparing what is there with what is wanted:
/// (matcher, effective command, timeout as the file stores it).
type HookKey = (Option<String>, String, Option<i64>);

/// One hook command inside a tool's JSON hooks file, next to everyone else's.
///
/// Claude Code and Codex keep a shell line under `timeout` in seconds; ZCode keeps a `process` hook
/// with `args` and `timeoutMs`, and switches its hooks on with `hooks.enabled`. Both are merged the
/// same way: our entries are recognised by the command they name, everyone else's are left exactly
/// where they are.
#[derive(Clone)]
pub struct HooksFile {
    /// The path as given: titles name it, and removal keeps a symlink a symlink.
    path: PathBuf,
    agent: String,
    scope: String,
    /// native event -> (harness event, matcher or None, timeout seconds)
    events: &'static [EventSpec],
    /// Inside a repository the backup goes to harness's ignored directory, not next to a tracked file.
    backup_dir: Option<PathBuf>,
    /// ZCode's dialect: `{"type": "process", command, args, timeoutMs}` under `hooks.events`.
    process: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EventSpec {
    pub native: &'static str,
    pub event: &'static str,
    pub matcher: Option<&'static str>,
    pub timeout_s: u64,
}

impl HooksFile {
    pub fn new(path: PathBuf, agent: &str, scope: &str, events: &'static [EventSpec]) -> Self {
        Self {
            process: agent == "zcode",
            path,
            agent: agent.to_string(),
            scope: scope.to_string(),
            events,
            backup_dir: None,
        }
    }

    pub fn with_backups(
        path: PathBuf,
        agent: &str,
        scope: &str,
        events: &'static [EventSpec],
        backup_dir: PathBuf,
    ) -> Self {
        let mut file = Self::new(path, agent, scope, events);
        file.backup_dir = Some(backup_dir);
        file
    }

    pub fn title(&self) -> String {
        format!("hooks in {}", short(&self.path))
    }

    fn target(&self) -> PathBuf {
        if self.path.is_symlink() {
            util::realpath(&self.path)
        } else {
            self.path.clone()
        }
    }

    fn load(&self) -> Result<Map<String, Value>> {
        match read_exact(&self.target())? {
            None => Ok(Map::new()),
            Some(text) => parse_json_file(&self.path, &text),
        }
    }

    /// The table of hook groups: Claude and Codex keep it directly under `hooks`; ZCode keeps it
    /// under `hooks.events`, beside the `enabled` switch that turns hooks on.
    fn hook_table<'a>(&self, data: &'a Map<String, Value>) -> Option<&'a Map<String, Value>> {
        let hooks = data.get("hooks")?.as_object()?;
        if self.process {
            hooks.get("events").and_then(Value::as_object)
        } else {
            Some(hooks)
        }
    }

    fn ours(&self, data: &Map<String, Value>) -> BTreeMap<String, Vec<HookKey>> {
        let mut found = BTreeMap::new();
        let Some(table) = self.hook_table(data) else {
            return found;
        };
        for (native, groups) in table {
            for group in groups.as_array().unwrap_or(&Vec::new()) {
                let Some(group) = group.as_object() else {
                    continue;
                };
                for hook in group
                    .get("hooks")
                    .and_then(Value::as_array)
                    .map(|list| list.as_slice())
                    .unwrap_or(&[])
                {
                    if is_ours(hook) {
                        let key = (
                            group
                                .get("matcher")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            self.command_key(hook),
                            self.hook_timeout(hook),
                        );
                        found
                            .entry(native.clone())
                            .or_insert_with(Vec::new)
                            .push(key);
                    }
                }
            }
        }
        found
    }

    pub fn state(&self) -> Result<String> {
        let ours = self.ours(&self.load()?);
        if ours.is_empty() {
            return Ok("missing".to_string());
        }
        Ok(if ours == self.desired() {
            "ok"
        } else {
            "outdated"
        }
        .to_string())
    }

    pub fn removable(&self) -> bool {
        self.state().as_deref() != Ok("missing") || self.backup_path().is_file()
    }

    pub fn obstacle(&self) -> String {
        obstacle(&self.target(), true)
    }

    /// How many hook commands in the file belong to someone else (they are left alone).
    pub fn others(&self) -> usize {
        let data = match self.load() {
            Ok(data) => data,
            Err(_) => return 0,
        };
        let Some(table) = self.hook_table(&data) else {
            return 0;
        };
        let mut count = 0;
        for groups in table.values() {
            for group in groups.as_array().unwrap_or(&Vec::new()) {
                for hook in group
                    .as_object()
                    .and_then(|group| group.get("hooks"))
                    .and_then(Value::as_array)
                    .map(|list| list.as_slice())
                    .unwrap_or(&[])
                {
                    if !is_ours(hook) {
                        count += 1;
                    }
                }
            }
        }
        count
    }

    fn hook_timeout(&self, hook: &Value) -> Option<i64> {
        if self.process {
            hook.get("timeoutMs")
                .and_then(Value::as_i64)
                .and_then(|millis| {
                    if millis % 1000 == 0 {
                        Some(millis / 1000)
                    } else {
                        None
                    }
                })
        } else {
            hook.get("timeout").and_then(Value::as_i64)
        }
    }

    fn command_key(&self, hook: &Value) -> String {
        if self.process {
            // Keep argv boundaries so the old duplicated shell line is detected as stale.
            return serde_json::json!([hook["type"], hook["command"], hook["args"]]).to_string();
        }
        hook["command"].as_str().unwrap_or_default().to_string()
    }

    fn desired(&self) -> BTreeMap<String, Vec<HookKey>> {
        let mut out = BTreeMap::new();
        for spec in self.events {
            let key = (
                spec.matcher.map(str::to_string),
                if self.process {
                    self.command_key(&self.process_group_value(spec)["hooks"][0])
                } else {
                    hook_command(spec.event, &self.agent, &self.scope)
                },
                Some(spec.timeout_s as i64),
            );
            out.insert(spec.native.to_string(), vec![key]);
        }
        out
    }

    fn group_value(&self, spec: &EventSpec) -> Value {
        let mut group = Map::new();
        if let Some(matcher) = spec.matcher {
            group.insert("matcher".to_string(), Value::String(matcher.to_string()));
        }
        let mut hook = Map::new();
        hook.insert("type".to_string(), Value::String("command".to_string()));
        hook.insert(
            "command".to_string(),
            Value::String(hook_command(spec.event, &self.agent, &self.scope)),
        );
        hook.insert("timeout".to_string(), Value::from(spec.timeout_s as i64));
        group.insert("hooks".to_string(), Value::Array(vec![Value::Object(hook)]));
        Value::Object(group)
    }

    fn process_group_value(&self, spec: &EventSpec) -> Value {
        let mut group = Map::new();
        if let Some(matcher) = spec.matcher {
            group.insert("matcher".to_string(), Value::String(matcher.to_string()));
        }
        let mut hook = Map::new();
        hook.insert("type".to_string(), Value::String("process".to_string()));
        let path = launcher();
        let file = if path.is_empty() { "harness" } else { &path };
        hook.insert("command".to_string(), Value::String(file.to_string()));
        hook.insert(
            "args".to_string(),
            Value::Array(
                ["hook", spec.event, "--agent", self.agent.as_str()]
                    .iter()
                    .map(|part| Value::String((*part).to_string()))
                    .collect(),
            ),
        );
        hook.insert(
            "timeoutMs".to_string(),
            Value::from((spec.timeout_s * 1000) as i64),
        );
        group.insert("hooks".to_string(), Value::Array(vec![Value::Object(hook)]));
        Value::Object(group)
    }

    fn take_out_ours(&self, data: &mut Map<String, Value>) {
        let Some(hooks) = data.get_mut("hooks").and_then(Value::as_object_mut) else {
            return;
        };
        let mut switch_only = false;
        let mut restore_switch = false;
        if self.process {
            let events_empty = match hooks.get_mut("events").and_then(Value::as_object_mut) {
                Some(events) => {
                    strip_table(events);
                    events.is_empty()
                }
                None => true,
            };
            if events_empty {
                hooks.remove("events");
                // Nothing is left but the switch harness turned on: the whole table goes, so the
                // backup can give back byte for byte what the file was.
                switch_only = hooks.len() == 1 && hooks.contains_key("enabled");
            }
            // Foreign hooks or other keys remain: put `hooks.enabled` back to the pre-install
            // value. Leaving the switch true would keep the file claiming hooks are on after
            // harness's entries are gone.
            restore_switch = !switch_only && !hooks.is_empty();
        } else {
            strip_table(hooks);
        }
        if restore_switch {
            self.restore_zcode_enabled(hooks);
        }
        if switch_only || hooks.is_empty() {
            data.remove("hooks");
        }
    }

    /// Put ZCode's `hooks.enabled` back to what the file held before harness first touched it.
    fn restore_zcode_enabled(&self, hooks: &mut Map<String, Value>) {
        let backup = self.backup_path();
        if let Ok(Some(text)) = read_exact(&backup) {
            if let Ok(held) = parse_json_file(&backup, &text) {
                match held
                    .get("hooks")
                    .and_then(Value::as_object)
                    .and_then(|table| table.get("enabled"))
                {
                    Some(value) => {
                        hooks.insert("enabled".to_string(), value.clone());
                    }
                    None => {
                        hooks.remove("enabled");
                    }
                }
                return;
            }
        }
        // Integrate turned the switch on. With no pre-install copy, do not leave it true.
        if hooks.get("enabled") == Some(&Value::Bool(true)) {
            hooks.insert("enabled".to_string(), Value::Bool(false));
        }
    }

    fn backup_path(&self) -> PathBuf {
        match &self.backup_dir {
            None => PathBuf::from(format!("{}.harness-backup", self.path.display())),
            Some(dir) => dir.join(format!(
                "{}.harness-backup",
                self.path.file_name().unwrap_or_default().to_string_lossy()
            )),
        }
    }

    /// Keep the file as it was before harness first touched it (never a copy that already has our hooks).
    fn backup(&self) -> Result<()> {
        let target = self.target();
        if !target.is_file() {
            return Ok(());
        }
        if !self.ours(&self.load()?).is_empty() {
            return Ok(());
        }
        let backup = self.backup_path();
        if let Some(parent) = backup.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&target, &backup)?;
        Ok(())
    }

    /// The backup is ours, and it is a copy of a file that may hold credentials: it does not outlive
    /// the wiring. The directory it made goes too, as far as it is empty.
    fn drop_backup(&self) {
        let backup = self.backup_path();
        if fs::remove_file(&backup).is_err() {
            return;
        }
        if let Some(dir) = &self.backup_dir {
            let mut chain = vec![dir.clone()];
            if let Some(parent) = dir.parent() {
                chain.push(parent.to_path_buf());
            }
            remove_if_empty(&chain);
        }
    }

    fn write(&self, data: &Map<String, Value>) -> Result<()> {
        let target = self.target();
        let current = read_exact(&target)?;
        require_writable(&target)?;
        self.backup()?;
        let unit = indent_of(current.as_deref().unwrap_or(""));
        let mut text = dump_json(&Value::Object(data.clone()), &unit);
        let current = current.unwrap_or_default();
        if current.is_empty() || current.ends_with('\n') {
            text.push('\n');
        }
        if newline_of(&current) == "\r\n" {
            text = text.replace('\n', "\r\n");
        }
        util::atomic_write(&target, &text, mode_of(&target))
    }

    /// The backup's exact text, when taking our hooks out leaves what it held.
    ///
    /// Compared after the same pruning, so an empty list or object the file had before us does not
    /// count as a difference.
    fn original(&self, data: &Map<String, Value>) -> Option<String> {
        let backup = self.backup_path();
        let text = read_exact(&backup).ok()??;
        let mut held = parse_json_file(&backup, &text).ok()?;
        self.take_out_ours(&mut held);
        (held == *data).then_some(text)
    }

    pub fn apply(&self) -> Result<String> {
        if self.state()? == "ok" {
            return Ok(String::new());
        }
        let mut data = self.load()?;
        self.take_out_ours(&mut data);
        let hooks = match data.get_mut("hooks") {
            Some(Value::Object(hooks)) => hooks,
            Some(_) => bail!(
                "the hooks table of {} is not a JSON object; harness will not overwrite it",
                self.path.display()
            ),
            None => {
                data.insert("hooks".to_string(), Value::Object(Map::new()));
                data.get_mut("hooks")
                    .and_then(Value::as_object_mut)
                    .expect("just inserted")
            }
        };
        let table = if self.process {
            // Configuration-file hooks are off until enabled: wiring is switching them on.
            hooks.insert("enabled".to_string(), Value::Bool(true));
            match hooks.get_mut("events") {
                Some(Value::Object(events)) => events,
                Some(_) => bail!(
                    "the hooks.events table of {} is not a JSON object; harness will not overwrite it",
                    self.path.display()
                ),
                None => {
                    hooks.insert("events".to_string(), Value::Object(Map::new()));
                    hooks
                        .get_mut("events")
                        .and_then(Value::as_object_mut)
                        .expect("just inserted")
                }
            }
        } else {
            hooks
        };
        for spec in self.events {
            let group = if self.process {
                self.process_group_value(spec)
            } else {
                self.group_value(spec)
            };
            match table.get_mut(spec.native) {
                Some(Value::Array(groups)) => groups.push(group),
                _ => {
                    table.insert(spec.native.to_string(), Value::Array(vec![group]));
                }
            }
        }
        self.write(&data)?;
        Ok(format!(
            "wrote {} hook(s) to {}",
            self.events.len(),
            short(&self.path)
        ))
    }

    pub fn remove(&self) -> Result<String> {
        if self.state()? == "missing" {
            if self.backup_path().is_file() {
                self.drop_backup();
                return Ok(format!(
                    "removed the backup harness kept of {}",
                    short(&self.path)
                ));
            }
            return Ok(String::new());
        }
        let target = self.target();
        require_writable(&target)?;
        let mut data = self.load()?;
        self.take_out_ours(&mut data);
        let original = self.original(&data);
        if let Some(original) = original {
            // Byte for byte what it was.
            util::atomic_write(&target, &original, mode_of(&target))?;
        } else if !data.is_empty() || self.path.is_symlink() {
            self.write(&data)?;
        } else {
            // Nothing but our hooks was in it: an empty file would be the only trace left.
            let _ = fs::remove_file(&self.path);
            if self.scope != "user" {
                if let Some(parent) = self.path.parent() {
                    remove_if_empty(&[parent.to_path_buf()]);
                }
            }
            self.drop_backup();
            return Ok(format!(
                "removed {} (it held only harness hooks)",
                short(&self.path)
            ));
        }
        self.drop_backup();
        Ok(format!("removed harness hooks from {}", short(&self.path)))
    }
}

fn strip_table(table: &mut Map<String, Value>) {
    for native in table.keys().cloned().collect::<Vec<_>>() {
        let Some(groups) = table.get_mut(&native).and_then(Value::as_array_mut) else {
            continue;
        };
        let mut kept: Vec<Value> = Vec::new();
        for group in groups.drain(..) {
            match group.as_object() {
                Some(map) => match map.get("hooks") {
                    Some(Value::Array(list)) => {
                        let remaining: Vec<Value> =
                            list.iter().filter(|hook| !is_ours(hook)).cloned().collect();
                        if !remaining.is_empty() {
                            let mut group = group;
                            if let Some(map) = group.as_object_mut() {
                                map.insert("hooks".to_string(), Value::Array(remaining));
                            }
                            kept.push(group);
                        }
                    }
                    _ => kept.push(group),
                },
                None => kept.push(group),
            }
        }
        if kept.is_empty() {
            table.remove(&native);
        } else {
            table.insert(native, Value::Array(kept));
        }
    }
}

/// The contract, between two markers, in a Markdown file the tool always loads.
///
/// Putting the block in and taking it out are exact inverses: the user's own text is never
/// reflowed, and the file ends the way it ended before (with a final newline or without one),
/// which is also how removal knows what to take back.
#[derive(Clone)]
pub struct InstructionBlock {
    path: PathBuf,
    /// A fixed block (the AGENTS.md import) overrides the contract text.
    text: Option<String>,
    create: bool,
    /// A file harness created may have needed directories too (.qoder/rules); they go with it, up to here.
    keep: PathBuf,
    noun: String,
    /// The git exclusion file uses its own markers and its own block, computed from git.
    exclusion: bool,
}

impl InstructionBlock {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            text: None,
            create: true,
            keep: PathBuf::new(),
            noun: "the contract".to_string(),
            exclusion: false,
        }
    }

    /// A directory harness stops at when it takes back what it created.
    pub fn stopping_at(mut self, keep: PathBuf) -> Self {
        self.keep = keep;
        self
    }

    fn with_text(path: PathBuf, text: String, noun: &str) -> Self {
        Self {
            path,
            text: Some(text),
            create: true,
            keep: PathBuf::new(),
            noun: noun.to_string(),
            exclusion: false,
        }
    }

    pub fn title(&self) -> String {
        format!("{} in {}", self.noun_title(), short(&self.path))
    }

    fn noun_title(&self) -> String {
        if self.noun == "the contract" {
            "contract".to_string()
        } else {
            self.noun.clone()
        }
    }

    fn block(&self) -> String {
        self.text.clone().unwrap_or_else(contract_block)
    }

    fn pattern(&self) -> &'static Regex {
        if self.exclusion {
            exclude_regex()
        } else {
            block_regex()
        }
    }

    fn target(&self) -> PathBuf {
        if self.path.is_symlink() {
            util::realpath(&self.path)
        } else {
            self.path.clone()
        }
    }

    fn read_target(&self, target: &Path) -> Result<Option<String>> {
        read_exact(target)
    }

    pub fn state(&self) -> Result<String> {
        let text = self.read_target(&self.target())?.unwrap_or_default();
        self.state_of(&text, &self.block())
    }

    fn state_of(&self, text: &str, block: &str) -> Result<String> {
        match self.pattern().find(text) {
            Some(found) => {
                let same = found.as_str().replace("\r\n", "\n") == block;
                Ok(if same { "ok" } else { "outdated" }.to_string())
            }
            None => Ok("missing".to_string()),
        }
    }

    /// The tracked file a write through this block's symlink would rewrite, if it would.
    ///
    /// `AGENTS.md -> docs/agent-guidance/ENTRY.md`, both in git: the contract would land in the
    /// project's own tracked document, dirty the worktree and can break the repository's own
    /// gates. A regular tracked file is where the contract normally lives and stays writable;
    /// a symlink to an untracked file is nobody's committed text and stays writable too.
    fn tracked_through_symlink(&self) -> Option<PathBuf> {
        if !self.path.is_symlink() {
            return None;
        }
        let target = self.target();
        let directory = target.parent().filter(|dir| dir.is_dir())?;
        let name = target.file_name()?.to_str()?;
        let (code, _, _) = util::git(
            directory,
            &[
                "--literal-pathspecs",
                "ls-files",
                "--error-unmatch",
                "--",
                name,
            ],
        );
        (code == 0).then_some(target)
    }

    pub fn obstacle(&self) -> String {
        let problem = obstacle(&self.target(), true);
        if !problem.is_empty() {
            return problem;
        }
        match self.tracked_through_symlink() {
            Some(tracked) => format!(
                "{} is a symlink to the tracked file {}; harness will not rewrite a tracked file \
                 through a symlink (make {} a regular file if the contract belongs there)",
                short(&self.path),
                short(&tracked),
                short(&self.path)
            ),
            None => String::new(),
        }
    }

    /// Write `block` into the file at `target`, taking over its line endings and final newline.
    fn apply_at(&self, target: &Path, block: &str) -> Result<String> {
        let current = self.read_target(target)?;
        if current.is_none() {
            if !self.create {
                return Ok(String::new());
            }
            util::atomic_write(target, &format!("{block}\n"), util::DEFAULT_MODE)?;
            return Ok(format!("wrote {} to {}", self.noun, short(&self.path)));
        }
        let current = current.expect("checked above");
        require_writable(target)?;
        let newline = newline_of(&current);
        let block = block.replace('\n', newline);
        let updated = match self.pattern().find(&current) {
            Some(found) => {
                let mut updated = String::with_capacity(current.len());
                updated.push_str(&current[..found.start()]);
                updated.push_str(&block);
                updated.push_str(&current[found.end()..]);
                updated
            }
            None if current.is_empty() => block, // an empty file: it stays a file when the block comes out
            None if current.ends_with('\n') => format!("{current}{newline}{block}{newline}"),
            None => format!("{current}\n\n{block}"),
        };
        util::atomic_write(target, &updated, mode_of(target))?;
        Ok(format!("wrote {} to {}", self.noun, short(&self.path)))
    }

    pub fn apply(&self) -> Result<String> {
        if self.state()? == "ok" {
            return Ok(String::new());
        }
        // An obstacle is a refusal, also when apply is called without the command's own check.
        let problem = self.obstacle();
        if !problem.is_empty() {
            return Err(HarnessError::refused(problem));
        }
        let block = self.block();
        self.apply_at(&self.target(), &block)
    }

    /// Take `block` (found by the same pattern) out of the file at `target`, leaving the text around
    /// it as it was — including the final newline the file had before harness came.
    fn remove_at(&self, target: &Path, keep: &Path) -> Result<String> {
        let current = self.read_target(target)?.unwrap_or_default();
        let Some(found) = self.pattern().find(&current) else {
            return Ok(String::new());
        };
        require_writable(target)?;
        let (before, after) = (&current[..found.start()], &current[found.end()..]);
        if before.is_empty() && (after == "\n" || after == "\r\n") {
            let _ = fs::remove_file(target); // harness created it: nothing but our block was ever in it
            let made = target.parent().unwrap_or(Path::new(".")).to_path_buf();
            let keep = if keep.as_os_str().is_empty() {
                self.path.parent().unwrap_or(Path::new("."))
            } else {
                keep
            };
            remove_empty_dirs(&made, keep);
            return Ok(format!(
                "removed {} (it held only {})",
                short(&self.path),
                self.noun
            ));
        }
        let (before, after) = if !after.is_empty() {
            // The file ended in a newline before us: one separator before the block, one newline after it.
            (
                without_last_newline(before).to_string(),
                without_first_newline(after).to_string(),
            )
        } else {
            // It did not: the two newlines before the block are ours, and nothing follows it.
            (
                without_last_newline(without_last_newline(before)).to_string(),
                String::new(),
            )
        };
        util::atomic_write(target, &format!("{before}{after}"), mode_of(target))?;
        Ok(format!("removed {} from {}", self.noun, short(&self.path)))
    }

    pub fn remove(&self) -> Result<String> {
        let keep = self.keep.clone();
        self.remove_at(&self.target(), &keep)
    }
}

/// `@AGENTS.md` in CLAUDE.md, for a repository whose contract lives in AGENTS.md.
///
/// The line sits between our markers, so harness can tell its own import from one the project
/// wrote, and take only its own back.
#[derive(Clone)]
pub struct ImportLine {
    block: InstructionBlock,
    agents_file: PathBuf,
}

const IMPORT_TEXT: &str = "@AGENTS.md";

impl ImportLine {
    pub fn new(path: PathBuf, agents_file: PathBuf) -> Self {
        Self {
            block: InstructionBlock::with_text(
                path,
                format!("{BLOCK_BEGIN}\n{IMPORT_TEXT}\n{BLOCK_END}"),
                "the AGENTS.md import",
            ),
            agents_file,
        }
    }

    pub fn title(&self) -> String {
        format!("import of AGENTS.md in {}", short(&self.block.path))
    }

    fn read(&self) -> Result<String> {
        Ok(self
            .block
            .read_target(&self.block.target())?
            .unwrap_or_default())
    }

    /// The project's own file is AGENTS.md, or imports it by itself.
    fn already(&self) -> Result<bool> {
        if let (Ok(a), Ok(b)) = (
            fs::canonicalize(&self.block.path),
            fs::canonicalize(&self.agents_file),
        ) {
            if a == b {
                return Ok(true);
            }
        }
        let outside = block_regex().replace_all(&self.read()?, "").into_owned();
        Ok(own_import_regex().is_match(&outside))
    }

    pub fn state(&self) -> Result<String> {
        let current = self.read()?;
        match block_regex().find(&current) {
            // The contract itself is in this file: nothing to import.
            Some(found) if !found.as_str().contains(IMPORT_TEXT) => Ok("ok".to_string()),
            None if self.already()? => Ok("ok".to_string()),
            _ => self.block.state_of(&current, &self.block.block()),
        }
    }

    pub fn removable(&self) -> Result<bool> {
        Ok(block_regex()
            .find(&self.read()?)
            .is_some_and(|found| found.as_str().contains(IMPORT_TEXT)))
    }

    pub fn apply(&self) -> Result<String> {
        if self.state()? == "ok" {
            return Ok(String::new());
        }
        let block = self.block.block();
        self.block.apply_at(&self.block.target(), &block)
    }

    pub fn remove(&self) -> Result<String> {
        if !self.removable()? {
            return Ok(String::new()); // an import the project wrote, or the contract: not ours to take out here
        }
        let keep = self.block.keep.clone();
        self.block.remove_at(&self.block.target(), &keep)
    }
}

/// A checkout-only file harness writes, listed in the repository's own exclude file.
///
/// `.claude/settings.local.json` belongs to one checkout and is never committed. Left untracked,
/// it fails the Definition-of-Done item `committed` for good. The exclude file (`git rev-parse
/// --git-path info/exclude`) is not committed either, and it is shared by the repository's linked
/// worktrees: the lines stay while any of them still has harness hooks in that file.
#[derive(Clone)]
pub struct GitExclude {
    root: PathBuf,
    relative: String,
    core: InstructionBlock,
}

impl GitExclude {
    pub fn new(root: PathBuf, relative: &str) -> Self {
        Self {
            core: InstructionBlock {
                path: root.join(relative),
                text: None,
                create: true,
                keep: PathBuf::new(),
                noun: format!("the exclusion of {relative}"),
                exclusion: true,
            },
            root,
            relative: relative.to_string(),
        }
    }

    pub fn title(&self) -> String {
        format!("git exclusion of {}", self.relative)
    }

    fn noun(&self) -> String {
        format!("the exclusion of {}", self.relative)
    }

    /// (exclude file, where the root sits in its working tree); `None` outside git.
    fn locate(&self) -> Option<(PathBuf, String)> {
        let (code, out, _) = util::git(
            &self.root,
            &["rev-parse", "--git-path", "info/exclude", "--show-prefix"],
        );
        if code != 0 || out.is_empty() {
            return None;
        }
        // An empty prefix was the last line, and went with the trailing whitespace.
        let mut lines = out.split('\n');
        let file = lines.next()?;
        let prefix = lines.next().unwrap_or("");
        Some((self.root.join(file), prefix.to_string()))
    }

    fn path(&self) -> PathBuf {
        self.locate()
            .map(|(file, _)| file)
            .unwrap_or_else(|| self.root.join(&self.relative))
    }

    /// Anchored to the top of the working tree; a glob character in a directory name is matched as itself.
    fn block(&self) -> String {
        let prefix = self.locate().map(|(_, prefix)| prefix).unwrap_or_default();
        let mut line = String::from("/");
        for c in format!("{prefix}{}", self.relative).chars() {
            if matches!(c, '\\' | '*' | '?' | '[') {
                line.push('\\');
            }
            line.push(c);
        }
        format!("{EXCLUDE_BEGIN}\n{line}\n{EXCLUDE_END}")
    }

    fn ignored_or_tracked(&self) -> bool {
        if util::git(&self.root, &["check-ignore", "-q", "--", &self.relative]).0 == 0 {
            return true;
        }
        let (code, out, _) = util::git(&self.root, &["ls-files", "--", &self.relative]);
        code == 0 && !out.is_empty()
    }

    /// The checkouts of this repository whose copy of the file still holds harness hooks.
    fn holders(&self, here: bool) -> Vec<PathBuf> {
        let Some((_, prefix)) = self.locate() else {
            return Vec::new();
        };
        let (code, out, _) = util::git(&self.root, &["worktree", "list", "--porcelain"]);
        if code != 0 {
            return Vec::new();
        }
        let this = util::git_toplevel(&self.root);
        let mut found = Vec::new();
        for line in out.lines() {
            let Some(tree) = line.strip_prefix("worktree ") else {
                continue;
            };
            let tree = PathBuf::from(tree);
            if !here
                && this
                    .as_deref()
                    .is_some_and(|top| util::realpath(&tree) == util::realpath(top))
            {
                continue;
            }
            if holds_our_hooks(&tree.join(&prefix).join(&self.relative)) {
                found.push(tree);
            }
        }
        found
    }

    pub fn state(&self) -> Result<String> {
        if self.locate().is_none() {
            return Ok("n/a".to_string()); // not a git repository: nothing counts the file as uncommitted
        }
        let text = read_exact(&self.path())?.unwrap_or_default();
        match exclude_regex().find(&text) {
            Some(found) => {
                let same = found.as_str().replace("\r\n", "\n") == self.block();
                Ok(if same { "ok" } else { "outdated" }.to_string())
            }
            None => Ok(if self.ignored_or_tracked() {
                "n/a"
            } else {
                "missing"
            }
            .to_string()),
        }
    }

    pub fn removable(&self) -> Result<bool> {
        Ok(matches!(self.state()?.as_str(), "ok" | "outdated") && self.holders(false).is_empty())
    }

    pub fn obstacle(&self) -> String {
        obstacle(&self.path(), true)
    }

    pub fn apply(&self) -> Result<String> {
        if matches!(self.state()?.as_str(), "ok" | "n/a") {
            return Ok(String::new());
        }
        let block = self.block();
        self.core.apply_at(&self.path(), &block)
    }

    pub fn remove(&self) -> Result<String> {
        if !matches!(self.state()?.as_str(), "ok" | "outdated") {
            return Ok(String::new());
        }
        if let Some(holder) = self.holders(true).first() {
            let path = holder.join(&self.relative);
            return Ok(format!(
                "kept {} in {}: {} still holds harness hooks",
                self.noun(),
                short(&self.path()),
                short(&path)
            ));
        }
        let keep = self
            .path()
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.root.clone());
        self.core.remove_at(&self.path(), &keep)
    }
}

fn holds_our_hooks(path: &Path) -> bool {
    match read_exact(path) {
        Err(_) => true, // cannot tell: it stays excluded
        Ok(text) => text.is_some_and(|text| ours_regex().is_match(&text)),
    }
}

/// harness's skill in a tool's skills directory — `<directory>/harness/SKILL.md` — written from
/// the skill the binary carries. A file harness wrote ends with its mark, so the next harness
/// replaces it and a file someone else wrote is never touched. A link harness made when it was a
/// checkout (`…/harness/data/skill`) is harness's too: it becomes the file.
#[derive(Clone)]
pub struct SkillFile {
    directory: PathBuf,
    path: PathBuf,
    /// The skills directory goes when harness's skill was all it held; the tool's home above it stays.
    keep: PathBuf,
}

/// The last line of the skill harness writes: what tells it from a file of someone else's.
const SKILL_MARK: &str =
    "<!-- harness: written by `harness integrate`, and replaced by it when harness is updated -->";

impl SkillFile {
    pub fn new(directory: PathBuf) -> Self {
        let path = directory.join(SKILL).join("SKILL.md");
        let keep = directory
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| directory.clone());
        Self {
            directory,
            path,
            keep,
        }
    }

    /// `~/.agents` is a convention, not a tool's home: harness usually makes it, and takes it back empty.
    pub fn kept_by(mut self, keep: PathBuf) -> Self {
        self.keep = keep;
        self
    }

    pub fn title(&self) -> String {
        format!("skill in {}", short(&self.path))
    }

    /// The skill as harness writes it.
    fn text(&self) -> String {
        format!("{}\n{SKILL_MARK}\n", crate::data::SKILL.trim_end())
    }

    fn entry(&self) -> PathBuf {
        self.directory.join(SKILL)
    }

    fn is_link(&self) -> bool {
        self.entry()
            .symlink_metadata()
            .is_ok_and(|meta| meta.file_type().is_symlink())
    }

    /// A link to a harness skill directory (…/harness/data/skill) from when harness was a checkout.
    fn made_by_harness(&self) -> bool {
        let Ok(target) = fs::read_link(self.entry()) else {
            return false;
        };
        let last: Vec<String> = target
            .components()
            .rev()
            .take(3)
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        last == [
            "skill".to_string(),
            "data".to_string(),
            "harness".to_string(),
        ]
    }

    pub fn state(&self) -> Result<String> {
        if self.is_link() {
            // Anyone can keep a skill called "harness" here; only a link of ours is ours to move.
            return Ok(if self.made_by_harness() {
                "outdated"
            } else {
                "foreign"
            }
            .to_string());
        }
        match read_exact(&self.path)? {
            Some(text) => {
                let text = text.replace("\r\n", "\n");
                if text == self.text() {
                    Ok("ok".to_string())
                } else if text.trim_end().ends_with(SKILL_MARK) {
                    Ok("outdated".to_string())
                } else {
                    Ok("foreign".to_string())
                }
            }
            None => Ok(if self.entry().exists() {
                "foreign"
            } else {
                "missing"
            }
            .to_string()),
        }
    }

    pub fn obstacle(&self) -> String {
        obstacle(&self.path, true)
    }

    pub fn apply(&self) -> Result<String> {
        let state = self.state()?;
        if matches!(state.as_str(), "ok" | "n/a") {
            return Ok(String::new());
        }
        if state == "foreign" {
            return Ok(format!(
                "left {} alone: it exists and harness did not put it there",
                short(&self.path)
            ));
        }
        fs::create_dir_all(&self.directory)?;
        if self.is_link() {
            let _ = fs::remove_file(self.entry());
        }
        fs::create_dir_all(self.entry())?;
        crate::util::atomic_write(&self.path, &self.text(), 0o644)?;
        Ok(format!("wrote the skill at {}", short(&self.path)))
    }

    pub fn remove(&self) -> Result<String> {
        if !matches!(self.state()?.as_str(), "ok" | "outdated") {
            return Ok(String::new());
        }
        let problem = self.obstacle();
        if !problem.is_empty() {
            return Err(HarnessError::new(problem));
        }
        if self.is_link() {
            let _ = fs::remove_file(self.entry());
            remove_empty_dirs(&self.directory, &self.keep);
            return Ok(format!("removed {}", short(&self.entry())));
        }
        let _ = fs::remove_file(&self.path);
        remove_empty_dirs(&self.entry(), &self.keep);
        Ok(format!("removed {}", short(&self.path)))
    }
}
/// `[notify] command` in engineer.toml.
#[derive(Clone)]
pub struct NotifyCommand {
    command: String,
    label: String,
}

impl NotifyCommand {
    pub fn new(command: String, label: &str) -> Self {
        Self {
            command,
            label: label.to_string(),
        }
    }

    pub fn title(&self) -> String {
        format!(
            "notify channel ({}) in {}",
            self.label,
            short(&paths::engineer_config())
        )
    }

    pub fn state(&self) -> Result<String> {
        let current = config::load_engineer()?.notify.command;
        Ok(if current == self.command {
            "ok"
        } else if current.is_empty() {
            "missing"
        } else {
            "foreign"
        }
        .to_string())
    }

    pub fn obstacle(&self) -> String {
        String::new()
    }

    pub fn apply(&self) -> Result<String> {
        match self.state()?.as_str() {
            "ok" => return Ok(String::new()),
            "foreign" => {
                return Ok("left [notify] command alone: another channel is configured".to_string());
            }
            _ => {}
        }
        config::set_value(
            &paths::engineer_config(),
            "notify",
            "command",
            &Value::String(self.command.clone()),
        )?;
        config::reload_engineer()?;
        Ok(format!("set the notify channel to {}", self.label))
    }

    pub fn remove(&self) -> Result<String> {
        if self.state().as_deref() != Ok("ok") {
            return Ok(String::new());
        }
        config::set_value(
            &paths::engineer_config(),
            "notify",
            "command",
            &Value::String(String::new()),
        )?;
        config::reload_engineer()?;
        Ok("cleared the notify channel".to_string())
    }
}

/// One reversible change a tool's wiring is made of.
#[derive(Clone)]
pub enum Action {
    Hooks(HooksFile),
    Contract(InstructionBlock),
    Import(ImportLine),
    Exclude(GitExclude),
    Skill(SkillFile),
    Notify(NotifyCommand),
}

impl Action {
    pub fn title(&self) -> String {
        match self {
            Action::Hooks(action) => action.title(),
            Action::Contract(action) => action.title(),
            Action::Import(action) => action.title(),
            Action::Exclude(action) => action.title(),
            Action::Skill(action) => action.title(),
            Action::Notify(action) => action.title(),
        }
    }

    pub fn state(&self) -> Result<String> {
        match self {
            Action::Hooks(action) => action.state(),
            Action::Contract(action) => action.state(),
            Action::Import(action) => action.state(),
            Action::Exclude(action) => action.state(),
            Action::Skill(action) => action.state(),
            Action::Notify(action) => action.state(),
        }
    }

    /// Is something of ours there for `remove` to take out?
    pub fn removable(&self) -> Result<bool> {
        Ok(match self {
            Action::Hooks(action) => action.removable(),
            Action::Import(action) => action.removable()?,
            Action::Exclude(action) => action.removable()?,
            Action::Contract(action) => matches!(action.state()?.as_str(), "ok" | "outdated"),
            Action::Skill(action) => matches!(action.state()?.as_str(), "ok" | "outdated"),
            Action::Notify(action) => matches!(action.state()?.as_str(), "ok" | "outdated"),
        })
    }

    /// Why writing would fail part-way, known before anything is written; empty when it can.
    pub fn obstacle(&self) -> String {
        match self {
            Action::Hooks(action) => action.obstacle(),
            Action::Contract(action) => action.obstacle(),
            Action::Import(action) => action.block.obstacle(),
            Action::Exclude(action) => action.obstacle(),
            Action::Skill(action) => action.obstacle(),
            Action::Notify(action) => action.obstacle(),
        }
    }

    pub fn apply(&self) -> Result<String> {
        match self {
            Action::Hooks(action) => action.apply(),
            Action::Contract(action) => action.apply(),
            Action::Import(action) => action.apply(),
            Action::Exclude(action) => action.apply(),
            Action::Skill(action) => action.apply(),
            Action::Notify(action) => action.apply(),
        }
    }

    pub fn remove(&self) -> Result<String> {
        match self {
            Action::Hooks(action) => action.remove(),
            Action::Contract(action) => action.remove(),
            Action::Import(action) => action.remove(),
            Action::Exclude(action) => action.remove(),
            Action::Skill(action) => action.remove(),
            Action::Notify(action) => action.remove(),
        }
    }

    /// How many foreign hook commands this action leaves alone (`Hooks` only, for `harness doctor`).
    pub fn others(&self) -> Option<usize> {
        match self {
            Action::Hooks(action) => Some(action.others()),
            _ => None,
        }
    }
}

// --- the tools -----------------------------------------------------------------------------

pub const CLAUDE_TOOLS: &str = "Bash|Write|Edit|MultiEdit|NotebookEdit|mcp__.*";
// Structured answers arrive only after a successful question. Do not run the
// authorization or failure hooks when a host merely asks the user a question.
const CLAUDE_POST_TOOLS: &str =
    "Bash|Write|Edit|MultiEdit|NotebookEdit|mcp__.*|AskUserQuestion|AskQuestion";

pub const CLAUDE_EVENTS: [EventSpec; 8] = [
    EventSpec {
        native: "SessionStart",
        event: "session-start",
        matcher: None,
        timeout_s: 20,
    },
    EventSpec {
        native: "UserPromptSubmit",
        event: "prompt",
        matcher: None,
        timeout_s: 15,
    },
    EventSpec {
        native: "PreToolUse",
        event: "pre-tool",
        matcher: Some(CLAUDE_TOOLS),
        timeout_s: 15,
    },
    EventSpec {
        native: "PostToolUse",
        event: "post-tool",
        matcher: Some(CLAUDE_POST_TOOLS),
        timeout_s: 10,
    },
    // A failed tool call: its command digest goes to the journal, and a repeated failure of one
    // command or a long stretch without a checkpoint gets a route note (M3, #257).
    EventSpec {
        native: "PostToolUseFailure",
        event: "post-tool-failure",
        matcher: Some(CLAUDE_TOOLS),
        timeout_s: 10,
    },
    EventSpec {
        native: "Stop",
        event: "stop",
        matcher: None,
        timeout_s: 120,
    },
    EventSpec {
        native: "PreCompact",
        event: "pre-compact",
        matcher: None,
        timeout_s: 15,
    },
    EventSpec {
        native: "SessionEnd",
        event: "session-end",
        matcher: None,
        timeout_s: 10,
    },
];

/// The Codex events harness answers.
///
/// Six are the kernel's own (session brief, prompt, before and after a tool, stop, session end).
/// The seventh, `PostModelRequest`, is where Codex reports what a model request spent
/// (`economics::meter`): it is the only place harness can read a Codex session's usage, and the hook
/// returns at once when the session names no round.
pub const CODEX_EVENTS: [EventSpec; 7] = [
    EventSpec {
        native: "SessionStart",
        event: "session-start",
        matcher: None,
        timeout_s: 20,
    },
    EventSpec {
        native: "UserPromptSubmit",
        event: "prompt",
        matcher: None,
        timeout_s: 15,
    },
    EventSpec {
        native: "PreToolUse",
        event: "pre-tool",
        matcher: None,
        timeout_s: 15,
    },
    EventSpec {
        native: "PostToolUse",
        event: "post-tool",
        matcher: None,
        timeout_s: 10,
    },
    EventSpec {
        native: "Stop",
        event: "stop",
        matcher: None,
        timeout_s: 120,
    },
    EventSpec {
        native: "SessionEnd",
        event: "session-end",
        matcher: None,
        // Codex warns and clamps larger SessionEnd timeouts to three seconds.
        timeout_s: 3,
    },
    EventSpec {
        native: "PostModelRequest",
        event: "post-model",
        matcher: None,
        timeout_s: 10,
    },
];

/// The ZCode events harness answers.
///
/// Its bundle defines seven (`SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PermissionRequest`,
/// `PostToolUse`, `PostToolUseFailure`, `Stop`), but `PermissionRequest` and `PostToolUseFailure`
/// have no harness counterpart: a hook named for them could only fail the tool's strict output
/// validation, so they stay unwired. There is no `PreCompact` or `SessionEnd` to port either.
pub const ZCODE_EVENTS: [EventSpec; 5] = [
    EventSpec {
        native: "SessionStart",
        event: "session-start",
        matcher: None,
        timeout_s: 20,
    },
    EventSpec {
        native: "UserPromptSubmit",
        event: "prompt",
        matcher: None,
        timeout_s: 15,
    },
    EventSpec {
        native: "PreToolUse",
        event: "pre-tool",
        matcher: Some(CLAUDE_TOOLS),
        timeout_s: 15,
    },
    EventSpec {
        native: "PostToolUse",
        event: "post-tool",
        matcher: Some(CLAUDE_TOOLS),
        timeout_s: 10,
    },
    EventSpec {
        native: "Stop",
        event: "stop",
        matcher: None,
        timeout_s: 120,
    },
];

/// The events harness wires into `agent`'s hooks file. Everything that is not Codex or ZCode speaks
/// Claude Code's dialect, and gets Claude Code's table.
pub fn events_of(agent: &str) -> &'static [EventSpec] {
    match agent {
        "codex" => &CODEX_EVENTS,
        "zcode" => &ZCODE_EVENTS,
        _ => &CLAUDE_EVENTS,
    }
}

/// The timeout, in seconds, that `agent` gives `event` — what a hook has to answer in.
///
/// It is the number harness itself wrote into the tool's file, so the hook and the tool agree on it
/// without either reading the other. An event this tool's table does not wire has no number of its own:
/// it gets the shortest any tool gives that event, and an event no tool wires gets the shortest in this
/// tool's table. Better a hook that answers early than one that leaves the decision to a timeout.
pub fn hook_timeout(agent: &str, event: &str) -> u64 {
    // `auto` names no event yet: the borrowed adapter wires it with [`ADAPTER_HOOK_TIMEOUT_S`], and
    // until the event is read the host's budget is that one — never the smallest in the table.
    if event.is_empty() || event == "auto" {
        return ADAPTER_HOOK_TIMEOUT_S;
    }
    let ours = events_of(agent);
    let wired = ours
        .iter()
        .find(|spec| spec.event == event)
        .or_else(|| {
            let all: [&[EventSpec]; 3] = [&CLAUDE_EVENTS, &CODEX_EVENTS, &ZCODE_EVENTS];
            all.into_iter()
                .flatten()
                .filter(|spec| spec.event == event)
                .min_by_key(|spec| spec.timeout_s)
        })
        .map(|spec| spec.timeout_s);
    wired.unwrap_or_else(|| ours.iter().map(|spec| spec.timeout_s).min().unwrap_or(10))
}

/// The timeout, in seconds, the borrowed-adapter wiring gives every hook it writes: `adapter_wire`
/// puts it into `~/.agent-hooks/hooks.json` next to `harness hook auto`. A hook wired that way answers
/// inside this budget.
pub const ADAPTER_HOOK_TIMEOUT_S: u64 = 30;

/// What harness knows about one tool, for `--list`, `plan` and `harness doctor`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolDef {
    pub name: &'static str,
    pub title: &'static str,
    pub level: &'static str,
    pub summary: &'static str,
    pub scopes: &'static [&'static str],
    pub default_scope: &'static str,
}

pub const TOOLS: [ToolDef; 25] = [
    ToolDef {
        name: "claude",
        title: "Claude Code",
        level: "enforced",
        summary: "session brief, message log, authorization gate, stop gate, compaction and transcript hooks; skill; contract",
        scopes: &["user", "project", "local"],
        default_scope: "user",
    },
    ToolDef {
        name: "codex",
        title: "Codex CLI (ChatGPT)",
        level: "enforced",
        summary: "the same hooks through Codex's hooks.json; skill; contract in AGENTS.md",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "zcode",
        title: "ZCode",
        level: "documented",
        summary: "session brief, message log, authorization gate and stop gate hooks (five of its seven events; a stop is refused at most three times per turn); skill; contract. Not exercised end to end here; uninstall restores hooks.enabled",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "gemini",
        title: "Gemini CLI",
        level: "experimental",
        summary: "wired via borrowed adapter (agent-hooks / agentseam → harness hook auto), not a new in-kernel dialect; skill + AGENTS.md always",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "opencode",
        title: "OpenCode",
        level: "experimental",
        summary: "in-process plugins; experimental skill + AGENTS.md, plus borrowed adapter (agent-hooks plugin bridge / agentseam) when on PATH",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "copilot",
        title: "GitHub Copilot (CLI / IDE hooks)",
        level: "experimental",
        summary: "experimental skill + AGENTS.md; borrowed adapter (agent-hooks / agentseam) when on PATH — no new in-kernel dialect",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "qoder",
        title: "Qoder",
        level: "contract",
        summary: "skill, AGENTS.md contract and a project rule file",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "minimax",
        title: "MiniMax Code",
        level: "contract",
        summary: "skill and AGENTS.md contract",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "dsh",
        title: "dsh",
        level: "contract",
        summary: "AGENTS.md contract; `harness drive` once a runner is configured",
        scopes: &["project"],
        default_scope: "project",
    },
    ToolDef {
        name: "claude-desktop",
        title: "Claude Desktop",
        level: "coexist",
        summary: "desktop app whose provider CC Switch manages; harness does not write its files",
        scopes: &[],
        default_scope: "user",
    },
    ToolDef {
        name: "grok",
        title: "Grok Build",
        level: "experimental",
        summary: "hooks in ~/.grok/hooks/harness.json from the published contract; experimental until a live gate is recorded",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "antigravity",
        title: "Antigravity CLI",
        level: "experimental",
        summary: "native hooks.json is not wired (JSON stdout dialect, named groups); borrowed adapter when agent-hooks is on PATH; skill + AGENTS.md always",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "openclaw",
        title: "OpenClaw",
        level: "contract",
        summary: "skill and AGENTS.md contract",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "hermes",
        title: "Hermes",
        level: "contract",
        summary: "skill and AGENTS.md contract; Hermes has its own hook dialect, not wired here",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "pi",
        title: "Pi",
        level: "contract",
        summary: "skill and AGENTS.md contract",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "oh-my-pi",
        title: "Oh My Pi",
        level: "contract",
        summary: "skill and AGENTS.md contract",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "kimi",
        title: "Kimi Code",
        level: "contract",
        summary: "skill and AGENTS.md contract; Kimi hooks are a separate dialect, not wired here",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "codebuddy",
        title: "CodeBuddy CLI",
        level: "experimental",
        summary: "Claude-shaped hooks in ~/.codebuddy/settings.json from the published contract; experimental until a live gate is recorded",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "workbuddy",
        title: "WorkBuddy",
        level: "contract",
        summary: "desktop app; skill and AGENTS.md contract until a live gate is recorded",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "agents",
        title: "AGENTS.md and shared skills (any other agent tool)",
        level: "contract",
        summary: "the contract in AGENTS.md and the skill in ~/.agents/skills, for tools that read either",
        scopes: &["user", "project"],
        default_scope: "user",
    },
    ToolDef {
        name: "loopx",
        title: "LoopX",
        level: "bridge",
        summary: "long-running goals: a task is pushed as a LoopX todo whose completion is validated by the task's Definition of Done (version matrix starts at 2.3.0; optional status pull)",
        scopes: &[],
        default_scope: "user",
    },
    ToolDef {
        name: "openviking",
        title: "OpenViking",
        level: "bridge",
        summary: "long-term memory: semantic recall in the brief and in `harness memory search`; http:// via std client, https:// via curl; files remain source of truth (stand-in verified; live server pending)",
        scopes: &[],
        default_scope: "user",
    },
    ToolDef {
        name: "orca",
        title: "Orca",
        level: "coexist",
        summary: "runs agents in panes with its own hooks; harness merges around them and records the pane per session",
        scopes: &[],
        default_scope: "user",
    },
    ToolDef {
        name: "cc-switch",
        title: "CC Switch",
        level: "coexist",
        summary: "decides which provider and model sit behind an alias; harness routes by alias and never writes its files",
        scopes: &[],
        default_scope: "user",
    },
    ToolDef {
        name: "key",
        title: "Key (HappyClaw-family chat workspace)",
        level: "channel",
        summary: "approval requests, stalls and standing grants reach the human in their chat",
        scopes: &["user"],
        default_scope: "user",
    },
];

pub fn claude_home() -> PathBuf {
    match std::env::var("CLAUDE_CONFIG_DIR") {
        Ok(chosen) if !chosen.trim().is_empty() => paths::expand_user(&chosen),
        _ => paths::user_home().join(".claude"),
    }
}

pub fn codex_home() -> PathBuf {
    match std::env::var("CODEX_HOME") {
        Ok(chosen) if !chosen.trim().is_empty() => paths::expand_user(&chosen),
        _ => paths::user_home().join(".codex"),
    }
}

/// A missing trust record disables the advice, never the human's ability to
/// decide in another registered client. Codex alone validates the digest.
pub(crate) fn codex_prompt_warning() -> Option<&'static str> {
    codex_untrusted_gates().contains(&"UserPromptSubmit").then_some(
        "Before replying in Codex chat, review the Harness UserPromptSubmit entry in /hooks. Its current position has no enabled trust record. Check the receipt before retrying.",
    )
}

/// Whether an installed Codex gate lacks an enabled trust record.
pub fn codex_hooks_untrusted() -> bool {
    !codex_untrusted_gates().is_empty()
}

/// Codex stores trust per file, event, matcher group and command position.
/// The digest belongs to Codex. We can detect missing records, not stale hashes.
pub(crate) fn codex_untrusted_gates() -> Vec<&'static str> {
    let home = codex_home();
    let hooks = home.join("hooks.json");
    let real = fs::canonicalize(&hooks).unwrap_or_else(|_| hooks.clone());
    let text = fs::read_to_string(&hooks).unwrap_or_default();
    let Ok(data) = serde_json::from_str::<Value>(&text) else {
        // Wiring reports missing and unreadable hook files separately.
        return Vec::new();
    };
    let config = fs::read_to_string(home.join("config.toml")).unwrap_or_default();
    let config = toml::from_str::<toml::Table>(&config).unwrap_or_default();
    let state = config.get("hooks").and_then(|hooks| hooks.get("state"));
    let trusted = |event: &str, group: usize, command: usize| {
        [&hooks, &real].iter().any(|path| {
            let key = format!("{}:{event}:{group}:{command}", path.display());
            state
                .and_then(|s| s.get(key.as_str()))
                .is_some_and(|entry| {
                    entry.get("enabled").and_then(toml::Value::as_bool) != Some(false)
                        && entry
                            .get("trusted_hash")
                            .and_then(toml::Value::as_str)
                            .is_some_and(|hash| !hash.trim().is_empty())
                })
        })
    };
    let mut missing = Vec::new();
    for (name, event) in [
        ("UserPromptSubmit", "user_prompt_submit"),
        ("PreToolUse", "pre_tool_use"),
        ("Stop", "stop"),
    ] {
        let Some(groups) = data["hooks"][name].as_array() else {
            continue;
        };
        if groups.iter().enumerate().any(|(i, group)| {
            group["hooks"].as_array().is_some_and(|commands| {
                commands
                    .iter()
                    .enumerate()
                    .any(|(j, command)| is_ours(command) && !trusted(event, i, j))
            })
        }) {
            missing.push(name);
        }
    }
    missing
}

fn zcode_home() -> PathBuf {
    paths::user_home().join(".zcode")
}

fn agents_md(project: &Project) -> PathBuf {
    project.root.join("AGENTS.md")
}

/// A tool by name; the names people actually use are aliases for the ones harness knows.
pub fn tool(name: &str) -> Result<ToolDef> {
    let wanted = name.trim().to_lowercase();
    let aliases: [(&str, &str); 32] = [
        ("claude-code", "claude"),
        ("cc", "claude"),
        ("chatgpt", "codex"),
        ("openai", "codex"),
        ("gemini-cli", "gemini"),
        ("google-gemini", "gemini"),
        ("github-copilot", "copilot"),
        ("gh-copilot", "copilot"),
        ("minimax-code", "minimax"),
        ("mmx", "minimax"),
        ("ccswitch", "cc-switch"),
        ("keyclaw", "key"),
        ("happyclaw", "key"),
        ("agents-md", "agents"),
        ("agents.md", "agents"),
        ("viking", "openviking"),
        ("ov", "openviking"),
        ("open-code", "opencode"),
        ("grok-build", "grok"),
        ("kimi-code", "kimi"),
        ("hermes-agent", "hermes"),
        ("antigravity-cli", "antigravity"),
        ("agy", "antigravity"),
        ("codebuddy-cli", "codebuddy"),
        ("deepseek-harness", "dsh"),
        ("claude-desktop-app", "claude-desktop"),
        ("omp", "oh-my-pi"),
        ("ohmypi", "oh-my-pi"),
        ("open-claw", "openclaw"),
        ("workbuddy-ai", "workbuddy"),
        ("qoder-cli", "qoder"),
        ("zcode-cli", "zcode"),
    ];
    let wanted = aliases
        .iter()
        .find(|(alias, _)| *alias == wanted)
        .map(|(_, name)| *name)
        .unwrap_or(wanted.as_str());
    TOOLS
        .iter()
        .find(|item| item.name == wanted)
        .copied()
        .ok_or_else(|| {
            HarnessError::new(format!(
                "unknown tool {name:?} (known: {})",
                TOOLS
                    .iter()
                    .map(|item| item.name)
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })
}

/// The changes that wire one tool in, its own piece first.
///
/// The first action is the one that decides whether the tool counts as wired at a scope: later
/// ones may be shared with other tools (the block in AGENTS.md is), and a shared piece alone says
/// nothing about this tool.
pub fn actions(name: &str, scope: &str, project: Option<&Project>) -> Vec<Action> {
    let project = match (scope, project) {
        ("project", Some(project)) | ("local", Some(project)) => project,
        _ => return user_actions(name),
    };
    match name {
        "claude" if scope == "local" => vec![
            Action::Hooks(HooksFile::with_backups(
                project.root.join(".claude").join("settings.local.json"),
                "claude",
                scope,
                &CLAUDE_EVENTS,
                project.local_dir().join("backups"),
            )),
            // .claude/settings.local.json belongs to one checkout and is never committed: the
            // exclude file keeps it from counting as uncommitted work.
            Action::Exclude(GitExclude::new(
                project.root.clone(),
                ".claude/settings.local.json",
            )),
        ],
        "claude" => vec![
            Action::Hooks(HooksFile::with_backups(
                project.root.join(".claude").join("settings.json"),
                "claude",
                scope,
                &CLAUDE_EVENTS,
                project.local_dir().join("backups"),
            )),
            Action::Contract(InstructionBlock::new(agents_md(project))),
            Action::Import(ImportLine::new(
                project.root.join("CLAUDE.md"),
                agents_md(project),
            )),
        ],
        "codex" => vec![
            Action::Hooks(HooksFile::with_backups(
                project.root.join(".codex").join("hooks.json"),
                "codex",
                scope,
                &CODEX_EVENTS,
                project.local_dir().join("backups"),
            )),
            Action::Contract(InstructionBlock::new(agents_md(project))),
        ],
        "qoder" => vec![
            Action::Contract(
                InstructionBlock::new(project.root.join(".qoder").join("rules").join("harness.md"))
                    .stopping_at(project.root.clone()),
            ),
            Action::Contract(InstructionBlock::new(agents_md(project))),
        ],
        "zcode" => {
            let _ = scope;
            vec![Action::Contract(InstructionBlock::new(agents_md(project)))]
        }
        "grok" => vec![
            Action::Hooks(HooksFile::with_backups(
                project
                    .root
                    .join(".grok")
                    .join("hooks")
                    .join("harness.json"),
                "grok",
                scope,
                &CLAUDE_EVENTS,
                project.local_dir().join("backups"),
            )),
            Action::Contract(InstructionBlock::new(agents_md(project))),
        ],
        "codebuddy" => vec![
            Action::Hooks(HooksFile::with_backups(
                project.root.join(".codebuddy").join("settings.json"),
                "codebuddy",
                scope,
                &CLAUDE_EVENTS,
                project.local_dir().join("backups"),
            )),
            Action::Contract(InstructionBlock::new(agents_md(project))),
        ],
        _ => vec![Action::Contract(InstructionBlock::new(agents_md(project)))],
    }
}

fn user_actions(name: &str) -> Vec<Action> {
    match name {
        "claude" => vec![
            Action::Hooks(HooksFile::new(
                claude_home().join("settings.json"),
                "claude",
                "user",
                &CLAUDE_EVENTS,
            )),
            Action::Contract(InstructionBlock::new(claude_home().join("CLAUDE.md"))),
            Action::Skill(SkillFile::new(claude_home().join("skills"))),
        ],
        "codex" => vec![
            Action::Hooks(HooksFile::new(
                codex_home().join("hooks.json"),
                "codex",
                "user",
                &CODEX_EVENTS,
            )),
            Action::Contract(InstructionBlock::new(codex_home().join("AGENTS.md"))),
            Action::Skill(SkillFile::new(codex_home().join("skills"))),
        ],
        "zcode" => vec![
            Action::Hooks(HooksFile::new(
                zcode_home().join("cli").join("config.json"),
                "zcode",
                "user",
                &ZCODE_EVENTS,
            )),
            Action::Contract(InstructionBlock::new(zcode_home().join("AGENTS.md"))),
            Action::Skill(SkillFile::new(zcode_home().join("skills"))),
        ],
        "qoder" => vec![Action::Skill(SkillFile::new(
            paths::user_home().join(".qoder").join("skills"),
        ))],
        "minimax" => vec![Action::Skill(SkillFile::new(
            paths::user_home().join(".minimax").join("skills"),
        ))],
        "grok" => vec![
            Action::Hooks(HooksFile::new(
                paths::user_home()
                    .join(".grok")
                    .join("hooks")
                    .join("harness.json"),
                "grok",
                "user",
                &CLAUDE_EVENTS,
            )),
            Action::Skill(SkillFile::new(
                paths::user_home().join(".grok").join("skills"),
            )),
        ],
        "openclaw" => vec![Action::Skill(SkillFile::new(
            paths::user_home().join(".openclaw").join("skills"),
        ))],
        "hermes" => vec![Action::Skill(SkillFile::new(
            paths::user_home().join(".hermes").join("skills"),
        ))],
        "pi" => vec![Action::Skill(SkillFile::new(
            paths::user_home().join(".pi").join("agent").join("skills"),
        ))],
        "oh-my-pi" => vec![Action::Skill(SkillFile::new(
            paths::user_home().join(".omp").join("agent").join("skills"),
        ))],
        "codebuddy" => vec![
            Action::Hooks(HooksFile::new(
                paths::user_home().join(".codebuddy").join("settings.json"),
                "codebuddy",
                "user",
                &CLAUDE_EVENTS,
            )),
            Action::Skill(SkillFile::new(
                paths::user_home().join(".codebuddy").join("skills"),
            )),
        ],
        "workbuddy" => vec![Action::Skill(SkillFile::new(
            paths::user_home().join(".workbuddy").join("skills"),
        ))],
        "agents" | "gemini" | "opencode" | "copilot" | "kimi" | "antigravity" => {
            vec![Action::Skill(
                SkillFile::new(paths::user_home().join(".agents").join("skills"))
                    .kept_by(paths::user_home()),
            )]
        }
        "key" => {
            if present("key").is_empty() {
                Vec::new()
            } else {
                // `launcher() or "harness"`: outside an installed checkout the channel still works
                // through the entry on PATH.
                let path = {
                    let found = launcher();
                    if found.is_empty() {
                        "harness".to_string()
                    } else {
                        found
                    }
                };
                vec![Action::Notify(NotifyCommand::new(
                    format!("{} channel key", shell_quote(&path)),
                    "Key",
                ))]
            }
        }
        _ => Vec::new(),
    }
}

/// Why nothing needs writing at this scope, when another route already brings harness in.
pub fn provided(name: &str, scope: &str) -> String {
    if name != "claude" || scope != "user" || !claude_plugin_installed() {
        return String::new();
    }
    let wired = HooksFile::new(
        claude_home().join("settings.json"),
        "claude",
        "user",
        &CLAUDE_EVENTS,
    )
    .state()
    .map(|state| state != "missing")
    .unwrap_or(false);
    if wired {
        return String::new(); // both are in: `harness doctor` says so, and `--remove` takes the settings hooks out
    }
    "Claude Code already has harness as a plugin, which brings the same hooks and the skill. \
     Nothing was written: with both, every hook would run twice. To use settings hooks instead, \
     uninstall the plugin first."
        .to_string()
}

pub fn notes(name: &str, scope: &str) -> Vec<String> {
    match name {
        "claude" => {
            let mut found = vec![
                "Alternative: install this repository as a Claude Code plugin instead \
                 (`/plugin install harness --marketplace Danceiny/harness`). One or the other: with both, \
                 every hook runs twice."
                    .to_string(),
            ];
            if scope == "project" {
                found.push(
                    "Project scope writes shared files; each engineer still needs `harness` on PATH \
                     (the hooks are silent where it is missing)."
                        .to_string(),
                );
            }
            found
        }
        "codex" => vec![
            "Codex reviews hooks before it runs them: open Codex, run `/hooks`, and trust the harness entries \
             (again after every `harness integrate codex`, because the trust is tied to the file's content)."
                .to_string(),
            "Codex has no native \"ask\" for a tool call: an irreversible action is refused and a request is \
             filed; you answer with `approve <id>` in the chat or `harness auth approve <id>`."
                .to_string(),
        ],
        "zcode" => vec![
            "ZCode's PermissionRequest and PostToolUseFailure hooks have no harness counterpart yet; \
             the other five of its seven events are wired."
                .to_string(),
            "Configuration-file hooks are off until `hooks.enabled` is true; integrating sets it, \
             which also turns on any other hooks the file already holds."
                .to_string(),
            "A stop is refused at most three times per turn: on the third refusal harness says plainly \
             what is still missing and lets the turn end."
                .to_string(),
            "For long tasks, let harness hold the loop: add a [runners.zcode] command to engineer.toml \
             and use `harness drive`."
                .to_string(),
        ],
        "qoder" | "minimax" | "openclaw" | "hermes" | "pi" | "oh-my-pi" | "kimi" | "workbuddy" => {
            vec![skill_tool_note(name)]
        }
        "grok" => vec![
            "Experimental: hooks are written from Grok Build's published contract and have not been \
             exercised against a live Grok session here. SessionStart and an allowing UserPromptSubmit \
             discard hook stdout, so the session brief does not arrive that way. Project hooks stay \
             silent until the folder is trusted (`/hooks-trust` or `--trust`). A stop can be refused \
             at most eight times in one turn. An irreversible action is refused and a request is filed; \
             Grok's own permission prompt is not the approval."
                .to_string(),
            skill_tool_note(name),
        ],
        "codebuddy" => vec![
            "Experimental: hooks are written from CodeBuddy's published contract and have not been \
             exercised against a live CodeBuddy session here. After `harness integrate codebuddy`, \
             review the entries in CodeBuddy's `/hooks` panel; changes do not apply until they are \
             approved there. Hooks are still Beta upstream."
                .to_string(),
            skill_tool_note(name),
        ],
        "antigravity" => vec![
            "Experimental: the native hooks.json contract needs a JSON stdout dialect (exit 2 is an \
             execution failure and fails open), named hook groups, and camelCase payloads. harness \
             has not added that dialect. When agent-hooks is on PATH, integrate asks it to install \
             its Antigravity adapter. No live gate has been recorded."
                .to_string(),
            skill_tool_note(name),
        ],
        "claude-desktop" => vec![
            "Claude Desktop is a different app from Claude Code. CC Switch manages its provider; \
             harness does not write its files. Drive Claude Code when a gate is required."
                .to_string(),
        ],
        "gemini" | "opencode" | "copilot" => vec![
            "Experimental: no in-kernel hook dialect yet. Prefer a borrowed adapter \
             (agent-hooks or agentseam) that speaks harness's exit-2 / stdout context dialect; \
             until then only the shared skill under ~/.agents/skills is installed. See \
             docs/integrations-landscape.md."
                .to_string(),
            skill_tool_note(name),
        ],
        "dsh" => vec![
            "dsh reads AGENTS.md and the shared skills root ~/.agents/skills. Official Claude/Codex hook \
             bridges exist upstream; they are not wired here, and a live session has not hit harness gates. \
             Level stays contract. Add a [runners.dsh] command to engineer.toml to let `harness drive` hold \
             the loop, for example [\"dsh\", \"--profile\", \"headless\", \"{prompt}\"]."
                .to_string(),
        ],
        "loopx" => vec![
            "Bind a goal per project with `harness loopx bind <goal-id>`; then `harness loopx push` (or every \
             new task, while [loopx] mirror is on) adds the task to it. Claiming and completing the todo stay \
             with LoopX's own lease protocol. Optional read-only status pull is `loopx::status_pull`. \
             Supported CLI matrix starts at 2.3.0 — see loopx::SUPPORTED."
                .to_string(),
        ],
        "openviking" => vec![
            "Nothing to install: with [memory] backend = \"auto\" harness uses the server the `ov` CLI is \
             configured for. http:// uses the std client; https:// needs curl on PATH. Files remain the \
             source of truth. Mem0 is an experimental second backend (see docs/integrations-landscape.md)."
                .to_string(),
        ],
        "key" => {
            if !present(name).is_empty() {
                vec![
                    "Messages name the chat the workspace is answering (HAPPYCLAW_CHAT_JID): outside a turn, \
                     Key keeps one for the web page unless it names a chat. Decisions typed in the chat \
                     (`approve <request id>`) are the human's only where that chat is registered: list it \
                     under [auth] channels, and have the workspace set HARNESS_HUMAN_CHANNEL to that name on \
                     the turns that carry a person's message. A session an SDK starts takes a prompt for a \
                     program's until then; they answer with `harness auth approve` in a terminal."
                        .to_string(),
                ]
            } else {
                vec![
                    "Run `harness integrate key` inside a Key workspace (it sets HAPPYCLAW_WORKSPACE_IPC and provides \
                     `happyclaw-tool`). Elsewhere, point [notify] command at any program of yours."
                        .to_string(),
                ]
            }
        }
        _ => Vec::new(),
    }
}

fn skill_tool_note(name: &str) -> String {
    let title = tool(name).map(|item| item.title).unwrap_or("the tool");
    format!(
        "Nothing enforces the contract in {title}. For long tasks, let harness hold the loop: add a \
         [runners.{name}] command to engineer.toml and use `harness drive`."
    )
}

/// A short note when the tool is on this machine, else `''`.
pub fn present(name: &str) -> String {
    let home_note = |home: PathBuf| {
        if home.is_dir() {
            short(&home)
        } else {
            String::new()
        }
    };
    let on_path = |program: &str| {
        which(program)
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let path_or_home = |program: &str, home: PathBuf| {
        let found = on_path(program);
        if found.is_empty() {
            home_note(home)
        } else {
            found
        }
    };
    let app_bundle = |name: &str| {
        let applications = std::env::var_os("HARNESS_APPLICATIONS")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/Applications"));
        let candidate = applications.join(name);
        if candidate.exists() {
            short(&candidate)
        } else {
            String::new()
        }
    };
    match name {
        "claude" => {
            let found = on_path("claude");
            if found.is_empty() {
                home_note(claude_home())
            } else {
                found
            }
        }
        "codex" => {
            let found = on_path("codex");
            if found.is_empty() {
                home_note(codex_home())
            } else {
                found
            }
        }
        "zcode" => home_note(zcode_home()),
        "qoder" => home_note(paths::user_home().join(".qoder")),
        "minimax" => home_note(paths::user_home().join(".minimax")),
        "dsh" => home_note(paths::user_home().join(".dsh")),
        "agents" => "always available".to_string(),
        "claude-desktop" => app_bundle("Claude.app"),
        "grok" => path_or_home("grok", paths::user_home().join(".grok")),
        "antigravity" => {
            let found = on_path("agy");
            if !found.is_empty() {
                found
            } else {
                let cli = home_note(paths::user_home().join(".gemini").join("antigravity-cli"));
                if cli.is_empty() {
                    app_bundle("Antigravity.app")
                } else {
                    cli
                }
            }
        }
        "openclaw" => path_or_home("openclaw", paths::user_home().join(".openclaw")),
        "hermes" => path_or_home("hermes", paths::user_home().join(".hermes")),
        "pi" => path_or_home("pi", paths::user_home().join(".pi")),
        "oh-my-pi" => {
            let found = on_path("omp");
            if found.is_empty() {
                home_note(paths::user_home().join(".omp"))
            } else {
                found
            }
        }
        "kimi" => path_or_home("kimi", paths::user_home().join(".kimi-code")),
        "codebuddy" => {
            let found = on_path("codebuddy");
            if !found.is_empty() {
                found
            } else {
                let home = home_note(paths::user_home().join(".codebuddy"));
                if home.is_empty() {
                    app_bundle("CodeBuddy CN.app")
                } else {
                    home
                }
            }
        }
        "workbuddy" => {
            let home = home_note(paths::user_home().join(".workbuddy"));
            if !home.is_empty() {
                home
            } else {
                let app = app_bundle("WorkBuddy.app");
                if app.is_empty() {
                    app_bundle("WorkBuddy AI.app")
                } else {
                    app
                }
            }
        }
        "gemini" => {
            let found = on_path("gemini");
            if found.is_empty() {
                home_note(paths::user_home().join(".gemini"))
            } else {
                found
            }
        }
        "opencode" => {
            let found = on_path("opencode");
            if found.is_empty() {
                home_note(paths::user_home().join(".config").join("opencode"))
            } else {
                found
            }
        }
        "copilot" => {
            let found = on_path("copilot");
            if found.is_empty() {
                home_note(paths::user_home().join(".copilot"))
            } else {
                found
            }
        }
        "loopx" => on_path("loopx"),
        "openviking" => {
            let configured = config::load_engineer()
                .map(|engineer| engineer.memory.openviking.url.clone())
                .unwrap_or_default();
            if configured.is_empty() {
                on_path("ov")
            } else {
                configured
            }
        }
        "orca" => {
            // An app bundle is the one thing looked for outside the home and `PATH`; where, is
            // this machine's to say (`HARNESS_APPLICATIONS`, for a seat: nowhere).
            let applications = std::env::var_os("HARNESS_APPLICATIONS")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/Applications"));
            for candidate in [
                applications.join("Orca.app"),
                paths::user_home().join(".orca"),
            ] {
                if candidate.exists() {
                    return short(&candidate);
                }
            }
            String::new()
        }
        "cc-switch" => home_note(paths::user_home().join(".cc-switch")),
        "key" => {
            let in_workspace = std::env::var("HAPPYCLAW_WORKSPACE_IPC")
                .map(|value| !value.trim().is_empty())
                .unwrap_or(false);
            if in_workspace && which("happyclaw-tool").is_some() {
                "inside a Key workspace".to_string()
            } else {
                String::new()
            }
        }
        _ => String::new(),
    }
}

/// When the tool's directory or app is here but its CLI cannot start, say so.
///
/// Discovery still reports the directory: that is how `integrate` finds a tool to wire.
/// A missing CLI is not the same as a CLI that is present and cannot start. Only a
/// candidate that exists (on PATH, or a known shim, including a broken symlink) is probed
/// with `--version`. No model is called.
pub fn cli_cannot_start(name: &str) -> String {
    if present(name).is_empty() {
        return String::new();
    }
    let mut candidates = Vec::new();
    for program in cli_programs(name) {
        if let Some(path) = which(program) {
            candidates.push(path);
        } else if let Some(path) = path_entry(program) {
            candidates.push(path);
        }
    }
    for shim in cli_shims(name) {
        if fs::symlink_metadata(&shim).is_ok() {
            candidates.push(shim);
        }
    }
    if candidates.is_empty() {
        return String::new();
    }
    let mut reasons = Vec::new();
    for path in &candidates {
        match cli_start_problem(path) {
            None => return String::new(),
            Some(reason) => reasons.push(format!("{}: {reason}", path.display())),
        }
    }
    format!("found, but the CLI cannot start ({})", reasons.join("; "))
}

fn cli_programs(name: &str) -> &'static [&'static str] {
    match name {
        "claude" => &["claude"],
        "codex" => &["codex"],
        "zcode" => &["zcode"],
        "qoder" => &["qoder"],
        "minimax" => &["minimax"],
        "dsh" => &["dsh"],
        "gemini" => &["gemini"],
        "opencode" => &["opencode"],
        "copilot" => &["copilot"],
        "grok" => &["grok"],
        "antigravity" => &["agy"],
        "openclaw" => &["openclaw"],
        "hermes" => &["hermes"],
        "pi" => &["pi"],
        "oh-my-pi" => &["omp"],
        "kimi" => &["kimi"],
        "codebuddy" => &["codebuddy"],
        "loopx" => &["loopx"],
        _ => &[],
    }
}

fn cli_shims(name: &str) -> Vec<PathBuf> {
    let home = paths::user_home();
    match name {
        "qoder" => vec![home.join(".qoder").join("entry").join("qoder")],
        "grok" => vec![home.join(".grok").join("bin").join("grok")],
        "hermes" => vec![home.join(".hermes").join("hermes-agent").join("hermes")],
        "codebuddy" => vec![
            home.join(".codebuddy").join("bin").join("buddycn"),
            home.join(".codebuddy").join("bin").join("codebuddy"),
        ],
        _ => Vec::new(),
    }
}

/// A PATH entry that exists even when it is a broken symlink (`which` skips those).
fn path_entry(program: &str) -> Option<PathBuf> {
    let search = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&search) {
        let dir = if dir.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            dir
        };
        let candidate = dir.join(program);
        if fs::symlink_metadata(&candidate).is_ok() {
            return Some(candidate);
        }
    }
    None
}

fn cli_start_problem(path: &Path) -> Option<String> {
    let link = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(_) => return Some("missing".to_string()),
    };
    if link.file_type().is_symlink() && fs::metadata(path).is_err() {
        return Some("broken symlink".to_string());
    }
    if !is_executable(path) {
        return Some("not executable".to_string());
    }
    let (code, _, err) = util::capture(
        &util::strings(&[&path.to_string_lossy(), "--version"]),
        Path::new("."),
        util::patience(Duration::from_secs(4)),
        &[],
    );
    if code == 0 {
        None
    } else if code == 124 || err.contains("timed out") || err.contains("timeout") {
        Some("`--version` did not finish".to_string())
    } else {
        Some(format!("`--version` exited {code}"))
    }
}

/// Where Claude Code has `disableAllHooks: true`, when those files can be read.
pub fn claude_hooks_disabled(project: Option<&Project>) -> Vec<String> {
    let mut found = Vec::new();
    let mut paths = vec![
        claude_home().join("settings.json"),
        claude_home().join("settings.local.json"),
    ];
    if let Some(project) = project {
        paths.push(project.root.join(".claude").join("settings.json"));
        paths.push(project.root.join(".claude").join("settings.local.json"));
    }
    for path in paths {
        let Ok(Some(data)) = util::read_json(&path) else {
            continue;
        };
        if data.get("disableAllHooks") == Some(&Value::Bool(true)) {
            found.push(short(&path));
        }
    }
    found
}

/// Borrowed hook adapters on PATH (never vendored into the kernel).
pub fn borrowed_hook_adapters() -> Vec<String> {
    let mut found = Vec::new();
    for (program, label) in [
        ("agentseam", "agentseam (preferred)"),
        ("agent-hooks", "agent-hooks"),
        ("agenthooks", "agenthooks"),
        ("hitch", "hitch"),
    ] {
        if which(program).is_some() {
            found.push(label.to_string());
        }
    }
    found
}

/// Things worth showing in `harness doctor` that need no action.
pub fn facts(name: &str) -> Vec<String> {
    match name {
        "gemini" | "opencode" | "copilot" | "antigravity" => {
            let adapters = borrowed_hook_adapters();
            if adapters.is_empty() {
                vec![
                    "no borrowed hook adapter on PATH yet (agentseam / agent-hooks); \
                     experimental skill-only wiring — see docs/integrations-landscape.md"
                        .to_string(),
                ]
            } else {
                vec![format!(
                    "borrowed adapter available: {}; point it at `harness hook` (not yet auto-wired)",
                    adapters.join(", ")
                )]
            }
        }
        "claude" | "cc-switch" => model_aliases(&claude_home().join("settings.json")),
        "orca" => {
            let mut found = Vec::new();
            for (label, path) in [
                ("Claude Code", claude_home().join("settings.json")),
                ("Codex", codex_home().join("hooks.json")),
            ] {
                let count = count_commands(&path, ".orca/agent-hooks");
                if count > 0 {
                    found.push(format!(
                        "{count} Orca hook(s) in {label}'s file, left untouched"
                    ));
                }
            }
            if std::env::var("ORCA_PANE_KEY")
                .map(|value| !value.trim().is_empty())
                .unwrap_or(false)
            {
                found.push("this shell runs inside an Orca pane; sessions record it".to_string());
            }
            found
        }
        "loopx" => {
            let Some(path) = which("loopx") else {
                return Vec::new();
            };
            let (code, out, _) = util::capture(
                &util::strings(&[&path.to_string_lossy(), "--version"]),
                Path::new("."),
                util::patience(Duration::from_secs(20)),
                &[],
            );
            if code != 0 {
                return Vec::new();
            }
            out.lines()
                .next()
                .map(str::to_string)
                .filter(|line| !line.is_empty())
                .into_iter()
                .collect()
        }
        "openviking" => match crate::openviking::settings() {
            Err(error) => vec![format!(
                "not configured: {}",
                util::one_line(&error.message, 160)
            )],
            Ok(None) => vec![
                "not configured: set [memory.openviking] url in engineer.toml, or configure the `ov` CLI"
                    .to_string(),
            ],
            Ok(Some(conf)) => {
                let mut lines = vec![format!(
                    "configured: {} ({}, from {})",
                    conf.url,
                    if conf.key.is_empty() {
                        "no key"
                    } else {
                        "key set"
                    },
                    conf.source
                )];
                // The probe is a round trip: a fact is written, looked for and taken back. A server
                // that is up but keeps nothing fails here, which /health alone cannot tell.
                match crate::openviking::round_trip(2.0) {
                    Ok(probe) => lines.push(format!(
                        "round trip: ok — wrote {} and found it again (session {})",
                        probe.marker, probe.session_id
                    )),
                    Err(error) => {
                        let why = util::one_line(&error.message, 160);
                        if crate::openviking::healthy(2.0) {
                            lines.push(format!(
                                "round trip: no — the server is up but the fact did not come back: {why}"
                            ));
                        } else {
                            lines.push(format!("round trip: no — the server did not answer: {why}"));
                        }
                    }
                }
                if conf.url.starts_with("https://") {
                    lines.push("transport: https via curl".to_string());
                }
                lines
            }
        },
        _ => Vec::new(),
    }
}

/// Is this repository an active Claude Code plugin (which brings the same hooks)?
pub fn claude_plugin_installed() -> bool {
    let home = claude_home();
    let Ok(Some(data)) = util::read_json(&home.join("plugins").join("installed_plugins.json"))
    else {
        return false;
    };
    let names: Vec<String> = data
        .get("plugins")
        .and_then(Value::as_object)
        .map(|plugins| {
            plugins
                .keys()
                .filter(|name| name.split('@').next().unwrap_or("") == SKILL)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if names.is_empty() {
        return false;
    }
    let Ok(Some(settings)) = util::read_json(&home.join("settings.json")) else {
        return true;
    };
    let Some(enabled) = settings.get("enabledPlugins").and_then(Value::as_object) else {
        return true;
    };
    // Installed and switched off is not wired.
    names
        .iter()
        .any(|name| enabled.get(name) != Some(&Value::Bool(false)))
}

fn count_commands(path: &Path, needle: &str) -> usize {
    let Ok(Some(data)) = util::read_json(path) else {
        return 0;
    };
    data.get("hooks")
        .and_then(Value::as_object)
        .map(|hooks| {
            hooks
                .values()
                .filter_map(Value::as_array)
                .flat_map(|groups| groups.iter())
                .filter_map(|group| group.get("hooks").and_then(Value::as_array))
                .flatten()
                .filter(|hook| {
                    hook.as_object()
                        .and_then(|hook| hook.get("command"))
                        .and_then(Value::as_str)
                        .is_some_and(|command| command.contains(needle))
                })
                .count()
        })
        .unwrap_or(0)
}

const ALIAS_KEYS: [(&str, &str); 4] = [
    ("opus", "ANTHROPIC_DEFAULT_OPUS_MODEL"),
    ("sonnet", "ANTHROPIC_DEFAULT_SONNET_MODEL"),
    ("haiku", "ANTHROPIC_DEFAULT_HAIKU_MODEL"),
    ("default", "ANTHROPIC_MODEL"),
];

/// Which model each Claude alias resolves to here. Model names only: never keys or URLs.
fn model_aliases(settings: &Path) -> Vec<String> {
    let Ok(Some(data)) = util::read_json(settings) else {
        return Vec::new();
    };
    let Some(env) = data.get("env").and_then(Value::as_object) else {
        return Vec::new();
    };
    let pairs: Vec<String> = ALIAS_KEYS
        .iter()
        .filter_map(|(alias, key)| match env.get(*key).and_then(Value::as_str) {
            Some(value) if !value.trim().is_empty() => Some(format!("{alias} → {value}")),
            _ => None,
        })
        .collect();
    if pairs.is_empty() {
        Vec::new()
    } else {
        vec![format!(
            "model aliases in Claude Code's settings: {}",
            pairs.join(", ")
        )]
    }
}

// --- driving it -----------------------------------------------------------------------------

/// `[(tool, scope, actions)]` for the tools asked for, or every tool present.
#[derive(Clone)]
pub struct PlanRow {
    pub item: ToolDef,
    pub scope: String,
    pub actions: Vec<Action>,
    /// Set when the tool's own default scope needs a project and there is none: the tool is skipped
    /// with this reason instead of failing the command (→ `harness integrate` outside a repository).
    pub skipped: Option<String>,
}

pub fn plan(names: &[&str], scope: &str, project: Option<&Project>) -> Result<Vec<PlanRow>> {
    let chosen: Vec<ToolDef> = if names.is_empty() {
        TOOLS
            .iter()
            .filter(|item| !present(item.name).is_empty())
            .copied()
            .collect()
    } else {
        names
            .iter()
            .map(|name| tool(name))
            .collect::<Result<Vec<_>>>()?
    };
    let mut out = Vec::new();
    for item in chosen {
        let effective = if scope.is_empty() {
            item.default_scope
        } else {
            scope
        };
        if !item.scopes.contains(&effective) {
            out.push(PlanRow {
                item,
                scope: effective.to_string(),
                actions: Vec::new(),
                skipped: None,
            });
            continue;
        }
        // A project-scoped default (dsh and any future project-only tool) with no project in hand
        // is skipped, not fatal: the rest of the command still wires the user-scope tools. An
        // explicit `--scope project|local` without a project stays an error, as it always was.
        if matches!(effective, "project" | "local") && project.is_none() {
            if scope.is_empty() {
                out.push(PlanRow {
                    item,
                    scope: effective.to_string(),
                    actions: Vec::new(),
                    skipped: Some(
                        "needs a project: cd into the repository, or select one with `harness project use <id>`"
                            .to_string(),
                    ),
                });
                continue;
            }
            bail!("--scope {effective} needs a project: cd into the repository first");
        }
        out.push(PlanRow {
            item,
            scope: effective.to_string(),
            actions: actions(item.name, effective, project),
            skipped: None,
        });
    }
    Ok(out)
}

/// One action's state as `harness doctor` reads it.
#[derive(Clone)]
pub struct ActionState {
    pub scope: String,
    pub action: Action,
    pub state: String,
    pub problem: String,
}

#[derive(Clone)]
pub struct StatusRow {
    pub item: ToolDef,
    pub present: String,
    pub states: Vec<ActionState>,
}

/// One row per tool for `harness doctor`.
///
/// A file harness cannot read gives that action the state `unreadable`; the reason is in `problem`.
pub fn status_rows(project: Option<&Project>) -> Vec<StatusRow> {
    let mut rows = Vec::new();
    for item in TOOLS {
        let mut states = Vec::new();
        for scope in item.scopes {
            if matches!(*scope, "project" | "local") && project.is_none() {
                continue;
            }
            for action in actions(item.name, scope, project) {
                let (state, problem) = match action.state() {
                    Ok(state) => (state, String::new()),
                    Err(error) => ("unreadable".to_string(), error.message),
                };
                states.push(ActionState {
                    scope: scope.to_string(),
                    action,
                    state,
                    problem,
                });
            }
        }
        rows.push(StatusRow {
            item,
            present: present(item.name),
            states,
        });
    }
    rows
}

/// What `status_rows` found for one tool, as scope -> wired | stale | partial.
///
/// A scope counts only when the tool's own piece (its first action) is there.
pub fn wiring(_item: &ToolDef, states: &[ActionState]) -> BTreeMap<String, String> {
    let mut by_scope: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for state in states {
        by_scope
            .entry(state.scope.clone())
            .or_default()
            .push(state.state.as_str());
    }
    let mut out = BTreeMap::new();
    for (scope, found) in by_scope {
        if !matches!(found.first().copied(), Some("ok") | Some("outdated")) {
            continue;
        }
        if found.contains(&"outdated") {
            out.insert(scope, "stale".to_string());
        } else if found
            .iter()
            .skip(1)
            .any(|state| matches!(*state, "missing" | "unreadable"))
        {
            out.insert(scope, "partial".to_string());
        } else {
            out.insert(scope, "wired".to_string());
        }
    }
    out
}

/// The directories the agent tools load this user's skills from; `wired`, those of the tools harness is wired to.
pub fn skill_directories(wired: bool) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for item in TOOLS.iter().filter(|item| item.scopes.contains(&"user")) {
        let actions = actions(item.name, "user", None);
        let there = |action: &Action| {
            action
                .state()
                .is_ok_and(|state| matches!(state.as_str(), "ok" | "outdated"))
        };
        if wired
            && !actions.iter().any(there)
            && !(item.name == "claude" && claude_plugin_installed())
        {
            continue;
        }
        for action in &actions {
            if let Action::Skill(skill) = action {
                if !found.contains(&skill.directory) {
                    found.push(skill.directory.clone());
                }
            }
        }
    }
    found
}

/// Bring what an earlier version wrote for this user up to this one's, and return what could not be.
/// Only what is there and out of date: a tool that is not wired is not wired by an update.
pub fn refresh(say: &mut dyn FnMut(&str)) -> Vec<String> {
    let mut problems = Vec::new();
    for item in TOOLS {
        if !item.scopes.contains(&"user") {
            continue;
        }
        let actions = actions(item.name, "user", None);
        let wired = actions
            .first()
            .and_then(|own| own.state().ok())
            .is_some_and(|state| matches!(state.as_str(), "ok" | "outdated"));
        if !wired {
            continue;
        }
        for action in &actions {
            if !action.state().is_ok_and(|state| state == "outdated") {
                continue;
            }
            let obstacle = action.obstacle();
            let outcome = if obstacle.is_empty() {
                action.apply().map_err(|error| error.message)
            } else {
                Err(obstacle)
            };
            match outcome {
                Ok(done) if done.is_empty() => {}
                Ok(done) => say(&format!("{}: {done}", item.title)),
                Err(why) => problems.push(format!("{}: {why}", item.title)),
            }
        }
    }
    problems
}

// --- the command ---------------------------------------------------------------------------

/// The arguments `harness integrate` takes; the command line parses them, this runs them.
#[derive(Debug, Clone, Default)]
pub struct IntegrateArgs {
    pub tools: Vec<String>,
    pub scope: String,
    pub remove: bool,
    pub dry_run: bool,
    pub list: bool,
}

const DRY_APPLY: [(&str, &str); 5] = [
    ("ok", "up to date"),
    ("missing", "would be written"),
    ("outdated", "would be updated"),
    ("foreign", "left alone (not ours)"),
    ("n/a", "not applicable"),
];

const DRY_REMOVE: [(&str, &str); 2] = [
    ("foreign", "left alone (not ours)"),
    ("n/a", "not applicable"),
];

fn dry_word<'a>(table: &'a [(&'a str, &'a str)], state: &'a str) -> &'a str {
    table
        .iter()
        .find(|(key, _)| *key == state)
        .map(|(_, word)| *word)
        .unwrap_or(state)
}

/// Unwiring is the human's: without a terminal of their own (or a chat bridge they registered),
/// a process — an agent's shell most of all — cannot do it.
fn ensure_human() -> Result<()> {
    if auth::human_channel().is_empty() {
        return Err(HarnessError::refused(format!(
            "Unwiring harness from the agent tools is the human's to do, in a terminal of their own. {}",
            auth::ONLY_HUMAN
        )));
    }
    Ok(())
}

/// Hooks name no engineer: the machine home in the agent's environment decides who a session is.
const OTHER_HOME_NOTE: &str = "This engineer lives at {home}, not in the default home. An agent session \
     works as this engineer only when the agent is started with HARNESS_HOME={home} in its environment; \
     without it, sessions belong to the engineer in ~/.harness.";

fn in_another_home() -> bool {
    util::realpath(&machine::machine_home()) != util::realpath(&paths::user_home().join(".harness"))
}

/// The state of one action, or `blocked` (reason in the second value) when its file cannot be read or written.
fn state_for(action: &Action, removing: bool) -> (String, String) {
    let state = match action.state() {
        Ok(state) => state,
        Err(error) => return ("blocked".to_string(), error.message),
    };
    let writes = if removing {
        match action.removable() {
            Ok(writes) => writes,
            Err(error) => return ("blocked".to_string(), error.message),
        }
    } else {
        matches!(state.as_str(), "missing" | "outdated")
    };
    let problem = if writes {
        action.obstacle()
    } else {
        String::new()
    };
    if !problem.is_empty() {
        return ("blocked".to_string(), problem);
    }
    (state, String::new())
}

/// `harness integrate`: wire harness into the agent tools on this machine, or take it back out.
///
/// Returns the exit code; lines for the person go to `say`, problems to `problem` (the command
/// line sends them to stdout and stderr).
pub fn cmd_integrate(
    args: &IntegrateArgs,
    say: &mut dyn FnMut(&str),
    problem: &mut dyn FnMut(&str),
) -> Result<i32> {
    // Explicit context only (cwd repository, `-C`, `HARNESS_PROJECT`, `--project <id>`): the
    // registry's current project does not make `integrate` write into a repository you are not in.
    let project = crate::projects::explicit_project();
    if matches!(args.scope.as_str(), "project" | "local")
        && project
            .as_ref()
            .is_some_and(|project| !project.initialized())
    {
        bail!(
            "run `harness init` in this repository before a --scope {} integration",
            args.scope
        );
    }
    if args.list {
        for item in TOOLS {
            say(&format!(
                "{:<15} {:<12} {}",
                item.name,
                format!("[{}]", item.level),
                item.title
            ));
            let suffix = if present(item.name).is_empty() {
                " (not found here)".to_string()
            } else {
                let problem = cli_cannot_start(item.name);
                if problem.is_empty() {
                    String::new()
                } else {
                    format!(" ({problem})")
                }
            };
            say(&format!("{:<15} {:<12} {}{}", "", "", item.summary, suffix));
        }
        say("");
        for (level, meaning) in LEVELS {
            say(&format!("  {:<12} {}", level, meaning));
        }
        return Ok(util::EXIT_OK);
    }
    if args.remove && !args.dry_run {
        ensure_human()?;
    }
    let plans = plan(
        &args.tools.iter().map(String::as_str).collect::<Vec<_>>(),
        &args.scope,
        project.as_ref(),
    )?;
    if plans.is_empty() {
        say("No known agent tool was found on this machine. `harness integrate --list` shows what harness can wire in.");
        return Ok(util::EXIT_OK);
    }
    let mut problems = 0;
    for row in &plans {
        let item = row.item;
        if let Some(reason) = &row.skipped {
            say(&format!(
                "{} [{}] — skipped: {}",
                item.title, item.level, reason
            ));
            continue;
        }
        say(&format!(
            "{} [{}]{}",
            item.title,
            item.level,
            if item.scopes.is_empty() {
                String::new()
            } else {
                format!(" — scope: {}", row.scope)
            }
        ));
        if !item.scopes.is_empty() && !item.scopes.contains(&row.scope.as_str()) {
            say(&format!(
                "  nothing at --scope {}. {} is wired with: {}",
                row.scope,
                item.title,
                item.scopes
                    .iter()
                    .map(|known| format!("`harness integrate {} --scope {known}`", item.name))
                    .collect::<Vec<_>>()
                    .join(" or ")
            ));
        }
        let provided = if args.remove {
            String::new()
        } else {
            provided(item.name, &row.scope)
        };
        let actions: Vec<Action> = if provided.is_empty() {
            row.actions.clone()
        } else {
            say(&format!("  {provided}"));
            Vec::new()
        };
        let mut states: Vec<(String, String, String)> = Vec::new(); // (title, state, problem)
        for action in &actions {
            let (state, why) = state_for(action, args.remove);
            states.push((action.title(), state, why));
        }
        let blocked: Vec<&(String, String, String)> = states
            .iter()
            .filter(|(_, state, _)| state == "blocked")
            .collect();
        if args.dry_run {
            for (action, (title, state, why)) in actions.iter().zip(&states) {
                if state == "blocked" {
                    say(&format!("  {title}: would be left alone — {why}"));
                } else if args.remove && !matches!(state.as_str(), "foreign" | "n/a") {
                    let removable = action.removable().unwrap_or(false);
                    say(&format!(
                        "  {title}: {}",
                        if removable {
                            "would be removed"
                        } else {
                            "nothing to remove"
                        }
                    ));
                } else {
                    let word = if args.remove {
                        dry_word(&DRY_REMOVE, state)
                    } else {
                        dry_word(&DRY_APPLY, state)
                    };
                    say(&format!("  {title}: {word}"));
                }
            }
        } else if !blocked.is_empty() && !args.remove {
            // Whole or not at all: a tool with its hooks in and its contract out looks wired and is not.
            for (_, _, why) in &blocked {
                problem(&format!("harness: {why}"));
            }
            say(&format!("  nothing was written for {}", item.title));
            problems += blocked.len();
            continue;
        } else {
            for (action, (title, state, why)) in actions.iter().zip(&states) {
                if state == "n/a" {
                    continue; // e.g. no git exclusion outside git: "up to date" would claim one is there
                }
                let outcome = if state == "blocked" {
                    Err(HarnessError::new(why.clone()))
                } else if args.remove {
                    action.remove()
                } else {
                    action.apply()
                };
                match outcome {
                    Ok(result) => say(&format!(
                        "  {}",
                        if result.is_empty() {
                            format!(
                                "{title}: {}",
                                if args.remove {
                                    "nothing to remove"
                                } else {
                                    "up to date"
                                }
                            )
                        } else {
                            result
                        }
                    )),
                    Err(error) => {
                        problem(&format!("harness: {}", error.message));
                        problems += 1;
                    }
                }
            }
        }
        if actions.is_empty() && item.scopes.is_empty() {
            say(&format!("  {}", item.summary));
        }
        for fact in facts(item.name) {
            say(&format!("  · {fact}"));
        }
        if !args.remove && provided.is_empty() {
            for note in notes(item.name, &row.scope) {
                say(&format!("  note: {note}"));
            }
        }
    }
    // Borrowed adapter path for Gemini / OpenCode / Copilot / Antigravity — never a new in-kernel dialect.
    let adapter_tools: Vec<&str> = plans
        .iter()
        .map(|row| row.item.name)
        .filter(|name| crate::adapter_wire::ADAPTER_TOOLS.contains(name))
        .collect();
    if !adapter_tools.is_empty() {
        match crate::adapter_wire::wire(&adapter_tools, args.dry_run, args.remove) {
            Ok(lines) => {
                for line in &lines {
                    say(&format!("  adapter: {line}"));
                }
                if !args.dry_run && !args.remove {
                    if let Some((name, _)) = crate::adapter_wire::preferred_adapter() {
                        let _ = crate::adapter_wire::record_wired(&adapter_tools, name);
                    }
                }
            }
            Err(error) => {
                problem(&format!("harness: borrowed adapter: {}", error.message));
                problems += 1;
            }
        }
    }
    if !args.remove && in_another_home() {
        say("");
        say(&OTHER_HOME_NOTE.replace("{home}", &machine::machine_home().to_string_lossy()));
    }
    if !args.dry_run {
        journal::log(
            "integrate",
            None,
            vec![
                (
                    "tools",
                    Value::Array(
                        plans
                            .iter()
                            .map(|row| Value::String(row.item.name.to_string()))
                            .collect(),
                    ),
                ),
                (
                    "scope",
                    Value::String(if args.scope.is_empty() {
                        "default".to_string()
                    } else {
                        args.scope.clone()
                    }),
                ),
                ("removed", Value::Bool(args.remove)),
                ("problems", Value::from(problems as i64)),
            ],
        );
    }
    if problems > 0 {
        problem(&format!(
            "harness: {} file(s) were left as they are. Fix what is named above, then run `{}` again.",
            problems,
            if args.remove {
                "harness integrate --remove"
            } else {
                "harness integrate"
            }
        ));
        return Ok(util::EXIT_ERROR);
    }
    Ok(util::EXIT_OK)
}

// --- channel adapters ----------------------------------------------------------------------

/// Deliver one notify event into the Key chat this runner belongs to.
///
/// Runs `happyclaw-tool send_message --stdin`; `util::capture` cannot feed a child's stdin, so
/// this spawns the tool directly, with the same timeout and the same silence on success.
pub fn channel_key(event: &Value) -> i32 {
    let engineer = event
        .get("engineer_name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .or_else(|| event.get("engineer").and_then(Value::as_str))
        .unwrap_or("harness");
    let title = event.get("title").and_then(Value::as_str).unwrap_or("");
    let mut lines = vec![format!("[{engineer}] {title}")];
    if let Some(body) = event.get("body").and_then(Value::as_str) {
        if !body.is_empty() {
            lines.push(body.to_string());
        }
    }
    let context = ["project", "task", "request"]
        .iter()
        .filter_map(|key| event.get(*key).and_then(Value::as_str))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    if !context.is_empty() {
        lines.push(context);
    }
    let urgent = event
        .get("urgent")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut argv: Vec<String> = vec![
        "happyclaw-tool".to_string(),
        "send_message".to_string(),
        "--stdin".to_string(),
    ];
    if urgent {
        argv.push("--urgent".to_string());
    }
    // Key's host takes a message to a chat a person reads outside the web page only when the
    // message names that chat: one that names none stays on the web page whenever no turn is
    // running — a stall, an approval asked for after the turn, a task that needs someone.
    if let Some(chat) = key_chat() {
        argv.push("--channel".to_string());
        argv.push(chat);
    }
    let payload = lines.join("\n");
    match run_with_stdin(
        &argv,
        payload.as_bytes(),
        util::patience(Duration::from_secs(20)),
    ) {
        Ok((code, errors)) => {
            if code != 0 && !errors.is_empty() {
                eprint!("{errors}");
            }
            code
        }
        Err(why) => {
            eprintln!("harness channel key: {why}");
            1
        }
    }
}

/// The chat a Key workspace is answering, when it is one a person reads outside the web page.
///
/// It is in `HAPPYCLAW_CHAT_JID`, set by the workspace's host for the turn. The web page's own
/// chat (`web:<folder>`) is where an unnamed message goes anyway, and is not one a message can
/// be sent to by name.
fn key_chat() -> Option<String> {
    let chat = std::env::var("HAPPYCLAW_CHAT_JID").ok()?;
    let chat = chat.trim();
    (!chat.is_empty() && !chat.starts_with("web:")).then(|| chat.to_string())
}

/// `argv` with `input` on its stdin, to the end or the timeout, whichever comes first.
///
/// The child's stderr is read after it ends: a tool that writes more than a pipe holds while it
/// runs could make this wait, and the timeout then ends it.
fn run_with_stdin(
    argv: &[String],
    input: &[u8],
    timeout: Duration,
) -> std::result::Result<(i32, String), String> {
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let mut stdin = child.stdin.take().expect("just piped");
    let input = input.to_vec();
    let write = std::thread::spawn(move || {
        let _ = util::feed(&mut stdin, &input);
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error.to_string());
            }
        }
    };
    let _ = write.join();
    let errors = child
        .stderr
        .take()
        .map(|mut stderr| {
            let mut buffer = Vec::new();
            let _ = std::io::Read::read_to_end(&mut stderr, &mut buffer);
            String::from_utf8_lossy(&buffer).into_owned()
        })
        .unwrap_or_default();
    match status {
        Some(status) => Ok((status.code().unwrap_or(1), errors)),
        None => Err(timed_out(timeout)),
    }
}

/// How long a budget was, in a unit that still says something about it: ``300ms``, ``1.5s``, ``20s``.
///
/// `timeout.as_secs()` reported every sub-second budget as ``0 seconds`` — the tightest deadlines
/// described as no deadline at all (#434, #442).
///
/// The ``timed out after `` opening does not change, and only the unit after it is this function's to
/// choose. `upkeep::lockfiles` looks for exactly that text to tell a git call that ran out of time from
/// one that failed; `leases::release_container` and [`cli_start_problem`] look for ``timed out``. All
/// three read `util::run_timed`'s message rather than this one, which today reaches only the error line
/// `channel_key` prints — so this is the wording staying in step with the shared one, not a contract
/// this function is already load-bearing for.
///
/// This repeats `util::timed_out`, which is private to that module. The two should be one function;
/// promoting it is a change to `util.rs`, which another line holds (#439).
fn timed_out(timeout: Duration) -> String {
    let ms = timeout.as_millis();
    if ms < 1000 {
        format!("timed out after {}ms", ms)
    } else if ms % 1000 == 0 {
        format!("timed out after {}s", ms / 1000)
    } else {
        format!("timed out after {}s", timeout.as_secs_f64())
    }
}

/// One channel by name; `harness channel <name>` reads the event from stdin and hands it over.
pub fn channel(name: &str, event: &Value) -> Result<i32> {
    match name {
        "key" => Ok(channel_key(event)),
        _ => bail!("unknown channel {name:?} (known: key)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use serde_json::json;

    const SECRET: &str = "sk-ant-THIS-MUST-NEVER-BE-PRINTED-0123456789";

    /// The one probe outside the home and `PATH` follows `HARNESS_APPLICATIONS`, so a seat can
    /// say this machine has no app bundle, whatever is installed on the real one.
    #[test]
    fn orca_is_looked_for_where_the_applications_are() {
        let mut home = Home::new("harness-applications");
        let user = home.dir.path().join("user");
        fs::create_dir_all(&user).unwrap();
        home.set_more("HOME", user.to_str().unwrap());
        let nowhere = home.dir.path().join("nowhere");
        home.set_more("HARNESS_APPLICATIONS", nowhere.to_str().unwrap());
        assert_eq!(present("orca"), "");
        let installed = home.dir.path().join("Applications");
        fs::create_dir_all(installed.join("Orca.app")).unwrap();
        home.set_more("HARNESS_APPLICATIONS", installed.to_str().unwrap());
        assert_eq!(present("orca"), short(&installed.join("Orca.app")));
        // With the home's own marker it is found even where no app bundle is.
        fs::remove_dir_all(installed.join("Orca.app")).unwrap();
        home.set_more("HARNESS_APPLICATIONS", nowhere.to_str().unwrap());
        fs::create_dir_all(user.join(".orca")).unwrap();
        assert_eq!(present("orca"), short(&user.join(".orca")));
    }

    fn orca_hook() -> Value {
        json!({"hooks": [{"type": "command", "command": "~/.orca/agent-hooks/claude-hook.sh"}]})
    }

    /// A scratch machine whose user home holds the tool directories; nothing real is ever touched.
    ///
    /// `Home` holds the one environment lock for as long as it lives, so tests here never run
    /// alongside another test that changes the environment.
    struct World {
        home: Home,
        user: PathBuf,
        claude: PathBuf,
        codex: PathBuf,
        settings: PathBuf,
        memory: PathBuf,
        codex_hooks: PathBuf,
        codex_memory: PathBuf,
        zcode_config: PathBuf,
        zcode_memory: PathBuf,
        out: Vec<String>,
        err: Vec<String>,
    }

    impl World {
        fn new(prefix: &str) -> Self {
            let mut home = Home::new(prefix);
            let user = home.dir.path().join("user");
            fs::create_dir_all(&user).unwrap();
            home.set_more("HOME", user.to_str().unwrap());
            for key in [
                "CLAUDE_CONFIG_DIR",
                "CODEX_HOME",
                "HARNESS_PROJECT",
                "HARNESS_HUMAN_CHANNEL",
                "HAPPYCLAW_WORKSPACE_IPC",
                "ORCA_PANE_KEY",
                // an agent's markers must not leak in from the developer's own shell
                "CLAUDECODE",
                "CODEX_SANDBOX",
                "CODEX_SANDBOX_NETWORK_DISABLED",
                "CODEX_THREAD_ID",
                "GEMINI_CLI",
                "CURSOR_AGENT",
                "ZCODE_SESSION_ID",
                "ZCODE_PROJECT_DIR",
                "ZCODE_ENV",
            ] {
                home.set_more(key, "");
            }
            home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
            home.set_more("GIT_CONFIG_NOSYSTEM", "1");
            home.set_more("GIT_TERMINAL_PROMPT", "0");
            // `launcher()` needs a PATH entry that names `harness`: a test's own binary is
            // `harness-<hash>`, which is not a command a hook could name.
            let bin = user.join("bin");
            fs::create_dir_all(&bin).unwrap();
            let stand_in = bin.join("harness");
            fs::copy(std::env::current_exe().expect("the test binary"), &stand_in).unwrap();
            let path = format!(
                "{}:{}",
                bin.display(),
                std::env::var("PATH").unwrap_or_default()
            );
            home.set_more("PATH", &path);
            let claude = user.join(".claude");
            let codex = user.join(".codex");
            fs::create_dir_all(&claude).unwrap();
            fs::create_dir_all(&codex).unwrap();
            let world = Self {
                user: user.clone(),
                claude: claude.clone(),
                codex: codex.clone(),
                settings: claude.join("settings.json"),
                memory: claude.join("CLAUDE.md"),
                codex_hooks: codex.join("hooks.json"),
                codex_memory: codex.join("AGENTS.md"),
                zcode_config: user.join(".zcode").join("cli").join("config.json"),
                zcode_memory: user.join(".zcode").join("AGENTS.md"),
                out: Vec::new(),
                err: Vec::new(),
                home,
            };
            world.write_original_settings();
            world
        }

        fn write_original_settings(&self) {
            let original = json!({
                "env": {"ANTHROPIC_AUTH_TOKEN": SECRET, "ANTHROPIC_DEFAULT_OPUS_MODEL": "big-model"},
                "permissions": {"allow": ["Bash(git status)"]},
                "hooks": {"Stop": [orca_hook()], "Notification": [orca_hook()]},
            });
            fs::write(&self.settings, dump_json(&original, &Indent::Spaces(2))).unwrap();
        }

        /// The human answers through a chat bridge they registered: how a test acts for "at a terminal".
        fn speak_as_human(&mut self) {
            let file = paths::engineer_config();
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            util::atomic_write(&file, "[auth]\nchannels = [\"chat\"]\n", 0o600).unwrap();
            config::forget();
            self.home.set_more("HARNESS_HUMAN_CHANNEL", "chat");
        }

        fn run(&mut self, args: IntegrateArgs) -> std::result::Result<i32, HarnessError> {
            let mut out = Vec::new();
            let mut err = Vec::new();
            let code = cmd_integrate(&args, &mut |line| out.push(line.to_string()), &mut |line| {
                err.push(line.to_string())
            });
            self.out = out;
            self.err = err;
            code
        }

        fn integrate(&mut self, tools: &[&str]) -> i32 {
            self.run(IntegrateArgs {
                tools: tools.iter().map(|tool| tool.to_string()).collect(),
                ..IntegrateArgs::default()
            })
            .expect("integrate runs")
        }

        fn integrate_scope(&mut self, tools: &[&str], scope: &str) -> i32 {
            self.run(IntegrateArgs {
                tools: tools.iter().map(|tool| tool.to_string()).collect(),
                scope: scope.to_string(),
                ..IntegrateArgs::default()
            })
            .expect("integrate runs")
        }

        fn bytes(&self, path: &Path) -> Vec<u8> {
            fs::read(path).unwrap_or_default()
        }
    }

    fn our_commands(path: &Path) -> Vec<String> {
        let data = util::read_json(path).unwrap().expect("a hooks file");
        let mut found = Vec::new();
        if let Some(hooks) = data.get("hooks").and_then(Value::as_object) {
            let table = hooks
                .get("events")
                .and_then(Value::as_object)
                .unwrap_or(hooks);
            for groups in table.values() {
                for group in groups.as_array().unwrap_or(&Vec::new()) {
                    for hook in group
                        .get("hooks")
                        .and_then(Value::as_array)
                        .unwrap_or(&Vec::new())
                    {
                        let command = hook.get("command").and_then(Value::as_str).unwrap_or("");
                        let args = hook
                            .get("args")
                            .and_then(Value::as_array)
                            .map(|parts| {
                                parts
                                    .iter()
                                    .filter_map(Value::as_str)
                                    .collect::<Vec<_>>()
                                    .join(" ")
                            })
                            .unwrap_or_default();
                        let effective = if args.is_empty() {
                            command.to_string()
                        } else {
                            format!("{command} {args}")
                        };
                        if ours_regex().is_match(&effective) {
                            found.push(effective);
                        }
                    }
                }
            }
        }
        found
    }

    fn without_crlf(bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index..].starts_with(b"\r\n") {
                index += 2;
            } else {
                out.push(bytes[index]);
                index += 1;
            }
        }
        out
    }

    fn tree(root: &Path) -> Vec<(String, Vec<u8>, u32)> {
        fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, Vec<u8>, u32)>) {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                let name = path
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                let meta = fs::symlink_metadata(&path).unwrap();
                if meta.is_dir() {
                    walk(&path, base, out);
                } else if meta.file_type().is_symlink() {
                    out.push((
                        name,
                        fs::read_link(&path)
                            .expect("a link has a target")
                            .to_string_lossy()
                            .into_owned()
                            .into_bytes(),
                        0,
                    ));
                } else {
                    out.push((
                        name,
                        fs::read(&path).unwrap(),
                        meta.permissions().mode() & 0o777,
                    ));
                }
            }
        }
        let mut found = Vec::new();
        walk(root, root, &mut found);
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let (code, out, err) = util::git(dir, args);
        assert_eq!(code, 0, "git {args:?}: {err}");
        out
    }

    /// A scratch repository, adopted, that `HARNESS_PROJECT` names: the tests never chdir.
    fn adopted_repo(world: &mut World, name: &str) -> PathBuf {
        let repo = world.home.dir.path().join(name);
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "init",
            ],
        );
        fs::create_dir_all(repo.join(".harness")).unwrap();
        fs::write(
            repo.join(".harness/project.toml"),
            "[project]\nid = \"wired-test\"\n",
        )
        .unwrap();
        // The sandbox adopts like a person does: everything it wrote is committed.
        git(&repo, &["add", "-A"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "-m",
                "adopt",
            ],
        );
        world
            .home
            .set_more("HARNESS_PROJECT", repo.to_str().unwrap());
        repo
    }

    fn git_status_clean(repo: &Path) -> bool {
        util::git_status_lines(repo).is_none_or(|lines| lines.is_empty())
    }

    // --- merging -----------------------------------------------------------------------------

    #[test]
    fn rewiring_migrates_codex_session_end_to_the_host_limit() {
        let mut world = World::new("integ-session-end");
        assert_eq!(world.integrate(&["codex", "claude"]), 0);
        let mut codex = util::read_json(&world.codex_hooks).unwrap().unwrap();
        let timeout = &mut codex["hooks"]["SessionEnd"][0]["hooks"][0]["timeout"];
        assert_eq!(*timeout, 3);
        *timeout = json!(10);
        fs::write(&world.codex_hooks, dump_json(&codex, &Indent::Spaces(2))).unwrap();

        assert_eq!(world.integrate(&["codex", "claude"]), 0);
        let updated = util::read_json(&world.codex_hooks).unwrap().unwrap();
        codex["hooks"]["SessionEnd"][0]["hooks"][0]["timeout"] = json!(3);
        assert_eq!(updated, codex);
        let claude = util::read_json(&world.settings).unwrap().unwrap();
        assert_eq!(claude["hooks"]["SessionEnd"][0]["hooks"][0]["timeout"], 10);
    }

    #[test]
    fn structured_answers_are_wired_once_on_install_and_refresh() {
        let mut world = World::new("integ-structured");
        assert_eq!(world.integrate(&["claude"]), 0);
        let fresh = util::read_json(&world.settings).unwrap().unwrap();
        let plugin: Value = serde_json::from_str(include_str!("../../hooks/hooks.json")).unwrap();
        for hooks in [&fresh["hooks"], &plugin["hooks"]] {
            assert_eq!(hooks["PreToolUse"][0]["matcher"], CLAUDE_TOOLS);
            assert_eq!(hooks["PostToolUseFailure"][0]["matcher"], CLAUDE_TOOLS);
            assert_eq!(hooks["PostToolUse"].as_array().unwrap().len(), 1);
            assert_eq!(
                hooks["PostToolUse"][0]["matcher"],
                format!("{CLAUDE_TOOLS}|AskUserQuestion|AskQuestion")
            );
        }

        // Older installs could add the two questions separately to this file.
        // Preserve another command even when it shares that matcher with ours.
        let addon: Value = serde_json::from_str(include_str!(
            "../../docs/question-distillation/claude-structured.json"
        ))
        .unwrap();
        for had_addon in [false, true] {
            let mut old = fresh.clone();
            let post = &mut old["hooks"]["PostToolUse"];
            post[0]["matcher"] = json!(CLAUDE_TOOLS);
            let mut other = orca_hook();
            other["matcher"] = json!("AskUserQuestion|AskQuestion");
            let mut group = other.clone();
            if had_addon {
                group["hooks"]
                    .as_array_mut()
                    .unwrap()
                    .push(addon["hooks"]["PostToolUse"][0]["hooks"][0].clone());
            }
            post.as_array_mut().unwrap().push(group);
            fs::write(&world.settings, dump_json(&old, &Indent::Spaces(2))).unwrap();

            assert!(refresh(&mut |_| {}).is_empty());
            let updated = util::read_json(&world.settings).unwrap().unwrap();
            assert_eq!(
                updated["hooks"]["PostToolUse"],
                json!([other, fresh["hooks"]["PostToolUse"][0]])
            );
            let before = world.bytes(&world.settings);
            assert!(refresh(&mut |_| {}).is_empty());
            assert_eq!(before, world.bytes(&world.settings));
        }
    }

    #[test]
    fn wiring_merges_and_keeps_every_foreign_key_and_hook_in_place() {
        let mut world = World::new("integ-merge");
        let code = world.integrate(&["claude", "codex"]);
        assert_eq!(code, 0, "{:?}", world.out);
        assert_eq!(our_commands(&world.settings).len(), 8);
        // Six kernel hooks and `PostModelRequest`, where Codex reports what a model request spent.
        assert_eq!(our_commands(&world.codex_hooks).len(), 7);
        let codex = util::read_json(&world.codex_hooks).unwrap().unwrap();
        assert!(
            codex["hooks"]["PostModelRequest"].is_array(),
            "the metering hook is wired: {codex}"
        );
        assert!(world
            .out
            .iter()
            .any(|line| line.contains("Claude Code [enforced]")));
        assert!(world
            .out
            .iter()
            .any(|line| line.contains("Codex CLI (ChatGPT) [enforced]")));
        let after = util::read_json(&world.settings).unwrap().unwrap();
        assert_eq!(
            after["env"]["ANTHROPIC_AUTH_TOKEN"],
            Value::String(SECRET.into())
        );
        assert_eq!(after["env"]["ANTHROPIC_DEFAULT_OPUS_MODEL"], "big-model");
        assert_eq!(after["permissions"]["allow"][0], "Bash(git status)");
        assert_eq!(after["hooks"]["Notification"], json!([orca_hook()]));
        assert_eq!(
            after["hooks"]["Stop"][0],
            orca_hook(),
            "someone else's hook keeps its place"
        );
        assert_eq!(after["hooks"]["Stop"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn integrating_twice_changes_nothing() {
        let mut world = World::new("integ-twice");
        world.integrate(&["claude", "codex"]);
        let files = [
            world.settings.clone(),
            world.codex_hooks.clone(),
            world.memory.clone(),
            world.codex_memory.clone(),
        ];
        let snapshot: Vec<Vec<u8>> = files.iter().map(|path| world.bytes(path)).collect();
        let again = world.integrate(&["claude", "codex"]);
        assert_eq!(again, 0);
        assert!(
            world.out.iter().any(|line| line.contains("up to date")),
            "{:?}",
            world.out
        );
        for (path, before) in files.iter().zip(&snapshot) {
            assert_eq!(&world.bytes(path), before, "{path:?}");
        }
    }

    #[test]
    fn an_outdated_hook_is_replaced_not_duplicated() {
        let mut world = World::new("integ-stale");
        world.integrate(&["claude"]);
        let mut data = util::read_json(&world.settings).unwrap().unwrap();
        for groups in data["hooks"].as_object_mut().unwrap().values_mut() {
            for group in groups.as_array_mut().unwrap() {
                for hook in group["hooks"].as_array_mut().unwrap() {
                    let command = hook["command"].as_str().unwrap();
                    if ours_regex().is_match(command) {
                        let tail = command.split_once(' ').map(|(_, rest)| rest).unwrap_or("");
                        hook["command"] = Value::String(format!("/old/place/bin/harness {tail}"));
                    }
                }
            }
        }
        fs::write(&world.settings, dump_json(&data, &Indent::Spaces(2))).unwrap();
        let dry = world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                dry_run: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(dry, 0);
        assert!(world
            .out
            .iter()
            .any(|line| line.contains("would be updated")));
        world.integrate(&["claude"]);
        let commands = our_commands(&world.settings);
        assert_eq!(commands.len(), 8);
        assert!(!commands
            .iter()
            .any(|command| command.contains("/old/place")));
    }

    #[test]
    fn an_unknown_tool_name_is_an_error_that_lists_the_known_ones() {
        let error = tool("emacs").unwrap_err();
        assert!(error.message.contains("claude"), "{}", error.message);
    }

    #[test]
    fn names_people_actually_use_are_understood() {
        for (alias, name) in [
            ("chatgpt", "codex"),
            ("claude-code", "claude"),
            ("gemini-cli", "gemini"),
            ("github-copilot", "copilot"),
            ("open-code", "opencode"),
            ("minimax-code", "minimax"),
            ("keyclaw", "key"),
            ("ov", "openviking"),
            ("ccswitch", "cc-switch"),
            ("grok-build", "grok"),
            ("kimi-code", "kimi"),
            ("agy", "antigravity"),
            ("omp", "oh-my-pi"),
            ("deepseek-harness", "dsh"),
        ] {
            assert_eq!(tool(alias).unwrap().name, name, "{alias}");
        }
        assert_eq!(tool("gemini").unwrap().level, "experimental");
        assert_eq!(tool("grok").unwrap().level, "experimental");
        assert_eq!(tool("kimi").unwrap().level, "contract");
        assert_eq!(tool("claude-desktop").unwrap().level, "coexist");
        assert_eq!(TOOLS.len(), 25);
        assert_ne!(tool("grok").unwrap().level, "enforced");
        assert_ne!(tool("kimi").unwrap().level, "enforced");
        for title in [
            "Claude Code",
            "Claude Desktop",
            "Codex CLI (ChatGPT)",
            "Gemini CLI",
            "Grok Build",
            "Antigravity CLI",
            "OpenCode",
            "OpenClaw",
            "Hermes",
            "Pi",
            "Oh My Pi",
            "MiniMax Code",
            "Kimi Code",
            "dsh",
            "GitHub Copilot (CLI / IDE hooks)",
            "WorkBuddy",
            "CodeBuddy CLI",
            "ZCode",
            "Qoder",
        ] {
            assert!(
                TOOLS.iter().any(|item| item.title == title),
                "CC Switch tool missing from integrate --list: {title}"
            );
        }
    }

    #[test]
    fn grok_integrate_writes_its_own_hook_file_and_leaves_foreign_hooks() {
        let mut world = World::new("integ-grok");
        let hooks = world.user.join(".grok").join("hooks");
        fs::create_dir_all(&hooks).unwrap();
        let foreign = hooks.join("orca-status.json");
        fs::write(&foreign, "{\"hooks\":{}}\n").unwrap();
        let before = fs::read(&foreign).unwrap();
        let code = world.integrate(&["grok"]);
        assert_eq!(code, 0, "{:?} {:?}", world.out, world.err);
        let skill = world
            .user
            .join(".grok")
            .join("skills")
            .join("harness")
            .join("SKILL.md");
        assert!(skill.is_file(), "grok skill missing");
        let ours = hooks.join("harness.json");
        let text = fs::read_to_string(&ours).unwrap();
        assert!(text.contains("--agent grok"), "{text}");
        assert!(text.contains("Stop"), "{text}");
        assert_eq!(
            fs::read(&foreign).unwrap(),
            before,
            "foreign Grok hooks stay"
        );
        assert_eq!(tool("grok").unwrap().level, "experimental");
    }

    #[test]
    fn codebuddy_integrate_merges_hooks_into_settings() {
        let mut world = World::new("integ-codebuddy");
        let dir = world.user.join(".codebuddy");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("settings.json"),
            "{\n  \"theme\": \"dark\",\n  \"hooks\": {\"Stop\": [{\"hooks\": [{\"type\": \"command\", \"command\": \"echo foreign\"}]}]}\n}\n",
        )
        .unwrap();
        let code = world.integrate(&["codebuddy"]);
        assert_eq!(code, 0, "{:?} {:?}", world.out, world.err);
        let text = fs::read_to_string(dir.join("settings.json")).unwrap();
        assert!(text.contains("\"theme\""), "{text}");
        assert!(text.contains("echo foreign"), "{text}");
        assert!(text.contains("--agent codebuddy"), "{text}");
        assert_eq!(tool("codebuddy").unwrap().level, "experimental");
    }

    #[test]
    fn a_directory_without_a_startable_cli_is_not_reported_as_usable() {
        let mut world = World::new("integ-cli-down");
        let bin = world.user.join(".codebuddy").join("bin");
        fs::create_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink(world.user.join("missing-app"), bin.join("buddycn")).unwrap();
        let empty = world.home.dir.path().join("empty-path");
        fs::create_dir_all(&empty).unwrap();
        world.home.set_more("PATH", empty.to_str().unwrap());
        assert!(!present("codebuddy").is_empty());
        let problem = cli_cannot_start("codebuddy");
        assert!(problem.contains("cannot start"), "{problem}");
        assert!(problem.contains("broken symlink"), "{problem}");
        let code = world.run(IntegrateArgs {
            list: true,
            ..IntegrateArgs::default()
        });
        assert_eq!(code.unwrap(), 0);
        assert!(
            world.out.iter().any(|line| line.contains("cannot start")),
            "{:?}",
            world.out
        );
    }

    #[test]
    fn experimental_agents_mention_borrowed_adapters_in_facts() {
        let mut world = World::new("integ-borrow");
        let empty = world.home.dir.path().join("empty-path");
        fs::create_dir_all(&empty).unwrap();
        world.home.set_more("PATH", empty.to_str().unwrap());
        let lines = facts("gemini");
        assert!(
            lines.iter().any(|line| line.contains("agentseam")),
            "{lines:?}"
        );
        let bin = world.home.dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("agentseam"), "#!/bin/sh\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(bin.join("agentseam"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        world.home.set_more("PATH", bin.to_str().unwrap());
        assert_eq!(
            borrowed_hook_adapters(),
            vec!["agentseam (preferred)".to_string()]
        );
        let lines = facts("opencode");
        assert!(
            lines
                .iter()
                .any(|line| line.contains("agentseam (preferred)")),
            "{lines:?}"
        );
    }

    // --- removing ----------------------------------------------------------------------------

    #[test]
    fn remove_restores_the_files_to_what_they_were() {
        let mut world = World::new("integ-remove");
        world.speak_as_human();
        let before = world.bytes(&world.settings);
        world.integrate(&["claude", "codex", "agents"]);
        let code = world
            .run(IntegrateArgs {
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(code, 0, "{:?}", world.err);
        assert_eq!(world.bytes(&world.settings), before);
        assert!(
            !world.memory.exists(),
            "a file that held only our block is removed"
        );
        assert!(
            !world.claude.join("skills").exists(),
            "and so is the directory harness made for the link"
        );
        assert!(
            !world.codex_hooks.exists(),
            "a file that held only our hooks is removed"
        );
        assert!(!world.codex_memory.exists());
        assert!(
            world.codex.is_dir(),
            "a tool's own directory stays, empty or not"
        );
        assert!(
            !world.user.join(".agents").exists(),
            "~/.agents was harness's to make, and to take back"
        );
        assert!(
            !world.claude.join("settings.json.harness-backup").exists(),
            "the backup goes with the wiring"
        );
    }

    #[test]
    fn a_backup_holds_the_file_as_it_was_before_harness_touched_it() {
        let mut world = World::new("integ-backup");
        let before = world.bytes(&world.settings);
        let backup = world.claude.join("settings.json.harness-backup");
        world.integrate(&["claude"]);
        assert_eq!(world.bytes(&backup), before);
        let mut data = util::read_json(&world.settings).unwrap().unwrap();
        let stops = data["hooks"]["Stop"].as_array_mut().unwrap();
        let ours = stops.last_mut().unwrap();
        ours["hooks"][0]["timeout"] = json!(1); // out of date: the next run rewrites the file
        fs::write(&world.settings, dump_json(&data, &Indent::Spaces(2))).unwrap();
        world.integrate(&["claude"]);
        assert_eq!(
            world.bytes(&backup),
            before,
            "a later run must not overwrite the backup with our own output"
        );
        world.speak_as_human();
        world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(world.bytes(&world.settings), before);
        assert!(
            !backup.exists(),
            "a copy of a file with credentials in it does not outlive the wiring"
        );
        assert!(world.out.iter().all(|line| !line.contains(SECRET)));
        assert!(world.out.iter().all(|line| !line.contains("0123456789")));
    }

    #[test]
    fn remove_gives_back_the_exact_bytes_when_nothing_else_changed() {
        let mut world = World::new("integ-exact");
        let text = format!(
            "{{\"env\":{{\"A\":\"1\"}},\n    \"hooks\": {{\"Stop\": [{}]}}}}",
            serde_json::to_string(&orca_hook()).unwrap()
        );
        fs::write(&world.settings, &text).unwrap();
        world.integrate(&["claude"]);
        world.speak_as_human();
        world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(fs::read_to_string(&world.settings).unwrap(), text);
    }

    // --- files as they were ------------------------------------------------------------------

    #[test]
    fn a_dry_run_says_what_would_change_and_writes_nothing() {
        let mut world = World::new("integ-dry");
        let before = world.bytes(&world.settings);
        let code = world
            .run(IntegrateArgs {
                dry_run: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(code, 0);
        assert!(
            world
                .out
                .iter()
                .any(|line| line.contains("would be written")),
            "{:?}",
            world.out
        );
        assert!(world
            .out
            .iter()
            .all(|line| !line.contains("would be removed")));
        assert_eq!(world.bytes(&world.settings), before);
        assert!(!world.codex_hooks.exists());
        // Wired, the same lines say what a remove would take out.
        world.integrate(&["claude"]);
        let wired = world.bytes(&world.settings);
        world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                remove: true,
                dry_run: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        for title in [
            "hooks in ~/.claude/settings.json",
            "contract in ~/.claude/CLAUDE.md",
            "skill in ~/.claude/skills/harness/SKILL.md",
        ] {
            assert!(
                world
                    .out
                    .iter()
                    .any(|line| line.contains(title) && line.contains("would be removed")),
                "{title}: {:?}",
                world.out
            );
        }
        assert!(world
            .out
            .iter()
            .all(|line| !line.contains("would be written")));
        assert_eq!(
            world.bytes(&world.settings),
            wired,
            "a dry run writes nothing"
        );
    }

    #[test]
    fn a_dry_run_of_remove_with_nothing_wired_says_so() {
        let mut world = World::new("integ-dry-none");
        world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                remove: true,
                dry_run: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(
            world
                .out
                .iter()
                .filter(|line| line.contains(": nothing to remove"))
                .count(),
            3,
            "{:?}",
            world.out
        );
        assert!(world.out.iter().all(|line| !line.contains("would be")));
    }

    #[test]
    fn a_rewrite_keeps_the_indentation_the_file_already_had() {
        let mut world = World::new("integ-indent");
        let original = json!({
            "env": {"A": "1"},
            "hooks": {"Stop": [orca_hook()]},
        });
        fs::write(&world.settings, dump_json(&original, &Indent::Spaces(4))).unwrap();
        world.integrate(&["claude"]);
        let text = fs::read_to_string(&world.settings).unwrap();
        assert!(text.contains("\n    \"env\": {"), "{text}");
        assert!(
            !text.ends_with('\n'),
            "no trailing newline before, none after"
        );
    }

    #[test]
    fn the_file_mode_survives() {
        let mut world = World::new("integ-mode");
        fs::set_permissions(&world.settings, fs::Permissions::from_mode(0o600)).unwrap();
        world.integrate(&["claude"]);
        let mode = fs::metadata(&world.settings).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn a_settings_file_reached_through_a_symlink_stays_a_symlink() {
        let mut world = World::new("integ-symlink");
        let real = world.user.join("dotfiles").join("claude-settings.json");
        fs::create_dir_all(real.parent().unwrap()).unwrap();
        fs::write(&real, world.bytes(&world.settings)).unwrap();
        fs::remove_file(&world.settings).unwrap();
        symlink(&real, &world.settings).unwrap();
        world.integrate(&["claude"]);
        assert!(world.settings.is_symlink());
        assert_eq!(our_commands(&real).len(), 8);
    }

    #[test]
    fn a_broken_settings_file_is_refused_and_left_alone() {
        let mut world = World::new("integ-broken");
        fs::write(&world.settings, "{ this is not json").unwrap();
        let code = world.integrate(&["claude"]);
        assert_eq!(code, 1);
        assert!(
            world.err.iter().any(|line| line.contains("not valid JSON")),
            "{:?}",
            world.err
        );
        assert_eq!(
            fs::read_to_string(&world.settings).unwrap(),
            "{ this is not json"
        );
        assert!(world
            .out
            .iter()
            .any(|line| line.contains("nothing was written for Claude Code")));
        assert!(
            !world.memory.exists(),
            "a tool is wired whole or not at all"
        );
        assert!(!world.claude.join("skills").exists());
    }

    #[test]
    fn a_settings_file_that_does_not_hold_an_object_is_refused() {
        let mut world = World::new("integ-array");
        fs::write(&world.settings, "[]").unwrap();
        let code = world.integrate(&["claude"]);
        assert_eq!(code, 1);
        assert!(world
            .err
            .iter()
            .any(|line| line.contains("does not hold a JSON object")));
        assert_eq!(fs::read_to_string(&world.settings).unwrap(), "[]");
    }

    // --- byte-for-byte round trips -----------------------------------------------------------

    /// `integrate claude` then `integrate claude --remove` gives back every file, byte for byte.
    fn round_trip_claude(world: &mut World) -> Vec<(String, Vec<u8>, u32)> {
        world.speak_as_human();
        let before = tree(&world.user);
        world.integrate(&["claude"]);
        let wired = tree(&world.user);
        world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(tree(&world.user), before, "the home is what it was");
        wired
    }

    #[test]
    fn a_contract_file_with_crlf_line_endings_round_trips() {
        let mut world = World::new("integ-crlf");
        fs::write(&world.memory, b"# Mine\r\n\r\nAnswer briefly.\r\n").unwrap();
        let wired = round_trip_claude(&mut world);
        let memory = wired
            .iter()
            .find(|(name, _, _)| name == ".claude/CLAUDE.md")
            .unwrap();
        let text = &memory.1;
        assert!(text.starts_with(b"# Mine\r\n\r\nAnswer briefly.\r\n\r\n<!-- harness:begin -->"));
        assert!(
            !without_crlf(text).contains(&b'\n'),
            "the block takes the file's line endings"
        );
    }

    #[test]
    fn a_contract_file_without_a_final_newline_round_trips() {
        let mut world = World::new("integ-noeol");
        fs::write(&world.memory, b"# Mine\nAnswer briefly.").unwrap();
        let wired = round_trip_claude(&mut world);
        let memory = wired
            .iter()
            .find(|(name, _, _)| name == ".claude/CLAUDE.md")
            .unwrap();
        assert!(memory
            .1
            .starts_with(b"# Mine\nAnswer briefly.\n\n<!-- harness:begin -->"));
        assert!(
            memory.1.ends_with(b"<!-- harness:end -->"),
            "no final newline before, none after"
        );
    }

    #[test]
    fn an_empty_contract_file_stays_a_file() {
        let mut world = World::new("integ-emptymd");
        fs::write(&world.memory, b"").unwrap();
        let wired = round_trip_claude(&mut world);
        let memory = wired
            .iter()
            .find(|(name, _, _)| name == ".claude/CLAUDE.md")
            .unwrap();
        assert!(memory.1.starts_with(BLOCK_BEGIN.as_bytes()));
    }

    #[test]
    fn a_settings_file_of_whitespace_only_round_trips() {
        let mut world = World::new("integ-ws");
        fs::write(&world.settings, b"  \n").unwrap();
        let wired = round_trip_claude(&mut world);
        let settings = wired
            .iter()
            .find(|(name, _, _)| name == ".claude/settings.json")
            .unwrap();
        let data = util::parse_json(std::str::from_utf8(&settings.1).unwrap(), "settings").unwrap();
        assert_eq!(data["hooks"].as_object().unwrap().len(), 8);
    }

    #[test]
    fn an_empty_settings_file_round_trips() {
        let mut world = World::new("integ-empty");
        fs::write(&world.settings, b"").unwrap();
        round_trip_claude(&mut world);
    }

    #[test]
    fn crlf_settings_with_other_hooks_and_keys_round_trip() {
        let mut world = World::new("integ-crlfjson");
        let original = json!({
            "env": {"A": "1"},
            "permissions": {"allow": ["Bash(ls)"]},
            "hooks": {"Stop": [orca_hook()]},
        });
        let mut text = dump_json(&original, &Indent::Spaces(2));
        text.push('\n');
        fs::write(&world.settings, text.replace('\n', "\r\n")).unwrap();
        let wired = round_trip_claude(&mut world);
        let settings = wired
            .iter()
            .find(|(name, _, _)| name == ".claude/settings.json")
            .unwrap();
        assert!(
            !without_crlf(&settings.1).contains(&b'\n'),
            "the rewrite keeps CRLF line endings"
        );
        let data = util::parse_json(std::str::from_utf8(&settings.1).unwrap(), "settings").unwrap();
        assert_eq!(data["env"]["A"], "1");
        assert_eq!(data["permissions"]["allow"][0], "Bash(ls)");
        assert_eq!(data["hooks"]["Stop"][0], orca_hook());
    }

    #[test]
    fn file_modes_stay_what_they_were_and_the_backup_is_as_private() {
        let mut world = World::new("integ-modes");
        fs::set_permissions(&world.settings, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&world.memory, b"# Mine\n").unwrap();
        fs::set_permissions(&world.memory, fs::Permissions::from_mode(0o600)).unwrap();
        let wired = round_trip_claude(&mut world);
        let settings = wired
            .iter()
            .find(|(name, ..)| name == ".claude/settings.json")
            .unwrap();
        let memory = wired
            .iter()
            .find(|(name, ..)| name == ".claude/CLAUDE.md")
            .unwrap();
        assert_eq!((settings.2, memory.2), (0o600, 0o600));
        let backup = wired
            .iter()
            .find(|(name, ..)| name == ".claude/settings.json.harness-backup")
            .expect("the backup is kept while wired");
        assert_eq!(backup.2, 0o600, "the backup is as private");
    }

    #[test]
    fn no_backup_outlives_the_wiring() {
        let mut world = World::new("integ-backupgone");
        let wired = round_trip_claude(&mut world);
        assert!(wired
            .iter()
            .any(|(name, ..)| name == ".claude/settings.json.harness-backup"));
        assert!(tree(&world.user)
            .iter()
            .all(|(name, ..)| !name.ends_with(".harness-backup")));
    }

    // --- the contract block ------------------------------------------------------------------

    #[test]
    fn the_contract_goes_into_a_marked_block_and_the_users_text_stays() {
        let mut world = World::new("integ-block");
        fs::write(&world.memory, "# My rules\n\nAlways answer in Chinese.\n").unwrap();
        world.integrate(&["claude"]);
        let text = fs::read_to_string(&world.memory).unwrap();
        assert!(text.starts_with("# My rules\n\nAlways answer in Chinese.\n"));
        assert_eq!(text.matches(BLOCK_BEGIN).count(), 1);
        assert!(text.contains("Working as a harness engineer"));
        world.integrate(&["claude"]);
        assert_eq!(
            fs::read_to_string(&world.memory)
                .unwrap()
                .matches(BLOCK_BEGIN)
                .count(),
            1
        );
        world.speak_as_human();
        world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(
            fs::read_to_string(&world.memory).unwrap(),
            "# My rules\n\nAlways answer in Chinese.\n"
        );
    }

    // --- the skill ---------------------------------------------------------------------------

    /// The skill as the binary writes it: what it carries, then the mark.
    fn written_skill() -> String {
        format!("{}\n{SKILL_MARK}\n", crate::data::SKILL.trim_end())
    }

    #[test]
    fn the_skill_is_written_from_what_the_binary_carries_into_every_tool() {
        let mut world = World::new("integ-skill");
        world.integrate(&["claude", "codex", "agents"]);
        for directory in [&world.claude, &world.codex, &world.user.join(".agents")] {
            let file = directory.join("skills").join("harness").join("SKILL.md");
            assert!(file.is_file(), "{file:?}");
            assert_eq!(
                fs::read_to_string(&file).unwrap(),
                written_skill(),
                "{file:?}"
            );
        }
    }

    #[test]
    fn a_skill_an_earlier_harness_wrote_is_replaced_and_one_edited_by_hand_is_left() {
        let mut world = World::new("integ-oldskill");
        let file = world.claude.join("skills").join("harness").join("SKILL.md");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(
            &file,
            format!("---\nname: harness\n---\nAn earlier skill.\n{SKILL_MARK}\n"),
        )
        .unwrap();
        world.integrate(&["claude"]);
        assert_eq!(fs::read_to_string(&file).unwrap(), written_skill());
        // Edited by hand: it is no longer harness's, and stays as it is.
        fs::write(&file, "# my own notes on harness\n").unwrap();
        world.integrate(&["claude"]);
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "# my own notes on harness\n"
        );
        assert!(
            world
                .out
                .iter()
                .any(|line| line.contains("harness did not put it there")),
            "{:?}",
            world.out
        );
    }

    #[test]
    fn a_skill_directory_someone_else_put_there_is_not_replaced() {
        let mut world = World::new("integ-foreignskill");
        let foreign = world.claude.join("skills").join("harness");
        fs::create_dir_all(&foreign).unwrap();
        fs::write(foreign.join("SKILL.md"), "someone else's skill\n").unwrap();
        world.integrate(&["claude"]);
        assert!(!foreign.is_symlink());
        assert_eq!(
            fs::read_to_string(foreign.join("SKILL.md")).unwrap(),
            "someone else's skill\n"
        );
        world.speak_as_human();
        world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(
            fs::read_to_string(foreign.join("SKILL.md")).unwrap(),
            "someone else's skill\n",
            "a foreign skill is kept by remove too"
        );
    }

    #[test]
    fn a_path_that_only_ends_like_harnesss_is_not_harnesss() {
        let mut world = World::new("integ-lookalike");
        let lookalike = world.user.join("myharness").join("data").join("skill");
        fs::create_dir_all(&lookalike).unwrap();
        let link = world.claude.join("skills").join("harness");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(&lookalike, &link).unwrap();
        world.integrate(&["claude"]);
        world.speak_as_human();
        world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert!(link.is_symlink());
        assert_eq!(fs::read_link(&link).unwrap(), lookalike);
    }

    #[test]
    fn a_link_an_earlier_checkout_made_becomes_the_file_and_is_taken_back() {
        let mut world = World::new("integ-oldlink");
        let link = world.claude.join("skills").join("harness");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink("/gone/checkout/harness/src/harness/data/skill", &link).unwrap();
        let dry = world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                dry_run: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(dry, 0);
        assert!(
            world
                .out
                .iter()
                .any(|line| line.contains("would be updated")),
            "{:?}",
            world.out
        );
        world.integrate(&["claude"]);
        assert!(!link.is_symlink(), "the link became the file");
        assert_eq!(
            fs::read_to_string(link.join("SKILL.md")).unwrap(),
            written_skill()
        );
        world.speak_as_human();
        world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert!(!link.exists(), "the skill is taken back");
        assert!(!world.claude.join("skills").exists());
        assert!(world.claude.is_dir());
    }

    // --- what the hook commands say ----------------------------------------------------------

    #[test]
    fn hook_commands_carry_no_engineer_and_no_repository() {
        let mut world = World::new("integ-neutral");
        world.integrate(&["claude", "codex", "zcode"]);
        for path in [&world.settings, &world.codex_hooks, &world.zcode_config] {
            for command in our_commands(path) {
                assert!(!command.contains("HARNESS_HOME"), "{command}");
                assert!(
                    !command.contains(world.home.machine().to_string_lossy().as_ref()),
                    "{command}"
                );
                assert!(
                    command.contains("--agent claude")
                        || command.contains("--agent codex")
                        || command.contains("--agent zcode"),
                    "{command}"
                );
            }
        }
    }

    #[test]
    fn every_written_hook_command_is_the_running_harness_by_absolute_path() {
        let mut world = World::new("integ-launcher");
        world.integrate(&["claude"]);
        let expected = shell_quote(&launcher());
        for command in our_commands(&world.settings) {
            assert!(
                command.starts_with(&format!("{expected} hook ")),
                "{command} does not start this harness"
            );
        }
    }

    // --- ZCode -------------------------------------------------------------------------------

    #[test]
    fn zcode_is_wired_documented_with_five_of_its_seven_events() {
        assert_eq!(tool("zcode").unwrap().level, "documented");
        assert_ne!(tool("zcode").unwrap().level, "enforced");
        let names: Vec<&str> = ZCODE_EVENTS.iter().map(|spec| spec.native).collect();
        assert_eq!(
            names,
            vec![
                "SessionStart",
                "UserPromptSubmit",
                "PreToolUse",
                "PostToolUse",
                "Stop"
            ]
        );
    }

    #[test]
    fn a_fresh_zcode_config_gets_process_hooks_and_the_enabled_switch() {
        let mut world = World::new("integ-zcode");
        fs::create_dir_all(world.zcode_config.parent().unwrap()).unwrap();
        world.integrate(&["zcode"]);
        let config = util::read_json(&world.zcode_config).unwrap().unwrap();
        let hooks = config["hooks"].as_object().expect("the hooks table");
        assert_eq!(hooks["enabled"], json!(true), "hooks are off until enabled");
        let events = hooks["events"].as_object().unwrap();
        assert_eq!(events.len(), 5, "{:?}", events.keys().collect::<Vec<_>>());
        for (native, groups) in events {
            let group = groups.as_array().unwrap()[0].as_object().unwrap();
            let hook = group["hooks"].as_array().unwrap()[0].as_object().unwrap();
            assert_eq!(hook["type"], "process", "{native}");
            assert_eq!(
                hook["args"],
                json!(["hook", native_to_event(native), "--agent", "zcode"]),
                "{native}"
            );
            assert!(hook["timeoutMs"].as_i64().unwrap() > 0, "{native}");
            assert_eq!(hook["command"], launcher(), "{native}");
        }
        let pre_tool = events["PreToolUse"].as_array().unwrap()[0]
            .as_object()
            .unwrap();
        assert_eq!(pre_tool["matcher"], CLAUDE_TOOLS);
        assert_eq!(
            events["Stop"].as_array().unwrap()[0]["hooks"][0]["timeoutMs"],
            json!(120000)
        );
        // The contract lands in the AGENTS.md the bundle reads; the skill is linked.
        let text = fs::read_to_string(&world.zcode_memory).unwrap();
        assert!(text.contains(BLOCK_BEGIN));
        assert_eq!(
            fs::read_to_string(
                world
                    .user
                    .join(".zcode")
                    .join("skills")
                    .join("harness")
                    .join("SKILL.md")
            )
            .unwrap(),
            written_skill()
        );
    }

    fn native_to_event(native: &str) -> String {
        ZCODE_EVENTS
            .iter()
            .find(|spec| spec.native == native)
            .map(|spec| spec.event.to_string())
            .unwrap_or_default()
    }

    #[test]
    fn a_zcode_config_with_unknown_keys_and_foreign_hooks_keeps_them() {
        let mut world = World::new("integ-zcode-merge");
        fs::create_dir_all(world.zcode_config.parent().unwrap()).unwrap();
        let original = json!({
            "storage": {"dir": "~/Library/zcode"},
            "theme": "midnight",
            "hooks": {
                "enabled": false,
                "timeoutMs": 30000,
                "events": {"Stop": [orca_hook()]},
            },
        });
        fs::write(
            &world.zcode_config,
            dump_json(&original, &Indent::Spaces(2)),
        )
        .unwrap();
        world.integrate(&["zcode"]);
        let config = util::read_json(&world.zcode_config).unwrap().unwrap();
        assert_eq!(
            config["storage"]["dir"], "~/Library/zcode",
            "a key harness does not know stays"
        );
        assert_eq!(config["theme"], "midnight");
        assert_eq!(config["hooks"]["timeoutMs"], json!(30000));
        assert_eq!(
            config["hooks"]["enabled"],
            json!(true),
            "wiring switches hooks on"
        );
        let stop = config["hooks"]["events"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2, "someone else's hook keeps its place");
        assert_eq!(stop[0], orca_hook());
        assert_eq!(our_commands(&world.zcode_config).len(), 5);
    }

    #[test]
    fn zcode_remove_restores_hooks_enabled_when_foreign_hooks_remain() {
        let mut world = World::new("integ-zcode-enabled");
        fs::create_dir_all(world.zcode_config.parent().unwrap()).unwrap();
        let original = json!({
            "storage": {"dir": "~/Library/zcode"},
            "theme": "midnight",
            "hooks": {
                "enabled": false,
                "timeoutMs": 30000,
                "events": {"Stop": [orca_hook()]},
            },
        });
        fs::write(
            &world.zcode_config,
            dump_json(&original, &Indent::Spaces(2)),
        )
        .unwrap();
        world.integrate(&["zcode"]);
        let wired = util::read_json(&world.zcode_config).unwrap().unwrap();
        assert_eq!(wired["hooks"]["enabled"], json!(true));
        world.speak_as_human();
        world
            .run(IntegrateArgs {
                tools: vec!["zcode".to_string()],
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        let config = util::read_json(&world.zcode_config).unwrap().unwrap();
        assert_eq!(
            config["hooks"]["events"]["Stop"].as_array().unwrap(),
            &vec![orca_hook()],
            "someone else's hook stays"
        );
        assert_eq!(
            our_commands(&world.zcode_config).len(),
            0,
            "harness hooks are gone"
        );
        assert_eq!(
            config["hooks"]["enabled"],
            json!(false),
            "pre-install hooks.enabled is restored when foreign hooks remain"
        );
        assert_eq!(config["hooks"]["timeoutMs"], json!(30000));
        assert_eq!(config["theme"], "midnight");
        assert_eq!(config["storage"]["dir"], "~/Library/zcode");
    }

    #[test]
    fn zcode_repairs_a_shell_line_duplicated_in_process_args() {
        let mut world = World::new("integ-zcode-argv");
        fs::create_dir_all(world.zcode_config.parent().unwrap()).unwrap();
        world.integrate(&["zcode"]);
        let clean = util::read_json(&world.zcode_config).unwrap().unwrap();
        let mut stale = clean.clone();
        stale["hooks"]["events"]["SessionStart"][0]["hooks"][0]["command"] =
            json!(hook_command("session-start", "zcode", "user"));
        fs::write(&world.zcode_config, serde_json::to_vec(&stale).unwrap()).unwrap();
        world.integrate(&["zcode"]);
        assert_eq!(
            util::read_json(&world.zcode_config).unwrap().unwrap(),
            clean
        );
    }

    #[test]
    fn a_second_zcode_run_changes_nothing() {
        let mut world = World::new("integ-zcode-twice");
        fs::create_dir_all(world.zcode_config.parent().unwrap()).unwrap();
        world.integrate(&["zcode"]);
        let files = [world.zcode_config.clone(), world.zcode_memory.clone()];
        let snapshot: Vec<Vec<u8>> = files.iter().map(|path| world.bytes(path)).collect();
        world.integrate(&["zcode"]);
        assert!(world.out.iter().any(|line| line.contains("up to date")));
        let rows = status_rows(None);
        let zcode = rows.iter().find(|row| row.item.name == "zcode").unwrap();
        assert_eq!(
            wiring(&zcode.item, &zcode.states)
                .get("user")
                .map(String::as_str),
            Some("wired")
        );
        for (path, before) in files.iter().zip(&snapshot) {
            assert_eq!(&world.bytes(path), before, "{path:?}");
        }
    }

    #[test]
    fn a_broken_zcode_config_is_refused_and_nothing_is_written() {
        let mut world = World::new("integ-zcode-broken");
        fs::create_dir_all(world.zcode_config.parent().unwrap()).unwrap();
        fs::write(&world.zcode_config, "{ broken").unwrap();
        let before = world.bytes(&world.zcode_config);
        let code = world.integrate(&["zcode"]);
        assert_eq!(code, 1);
        assert!(world.err.iter().any(|line| line.contains("not valid JSON")));
        assert_eq!(
            world.bytes(&world.zcode_config),
            before,
            "the file is untouched"
        );
        assert!(
            !world.zcode_memory.exists(),
            "a tool is wired whole or not at all"
        );
        assert!(!world.user.join(".zcode").join("skills").exists());
    }

    #[test]
    fn the_zcode_backup_is_kept_while_wired_and_taken_back_with_it() {
        let mut world = World::new("integ-zcode-backup");
        fs::create_dir_all(world.zcode_config.parent().unwrap()).unwrap();
        let original = json!({"theme": "midnight"});
        fs::write(
            &world.zcode_config,
            dump_json(&original, &Indent::Spaces(2)),
        )
        .unwrap();
        let before = world.bytes(&world.zcode_config);
        world.integrate(&["zcode"]);
        let backup = PathBuf::from(format!("{}.harness-backup", world.zcode_config.display()));
        assert_eq!(world.bytes(&backup), before);
        world.speak_as_human();
        world
            .run(IntegrateArgs {
                tools: vec!["zcode".to_string()],
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(
            world.bytes(&world.zcode_config),
            before,
            "byte for byte what it was"
        );
        assert!(!backup.exists());
    }

    #[test]
    fn remove_is_the_humans_move() {
        let mut world = World::new("integ-zcode-gate");
        fs::create_dir_all(world.zcode_config.parent().unwrap()).unwrap();
        world.integrate(&["zcode"]);
        let before = world.bytes(&world.zcode_config);
        // No terminal, no chat bridge: refused, with what to do instead, and nothing changed.
        let error = world
            .run(IntegrateArgs {
                tools: vec!["zcode".to_string()],
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap_err();
        assert_eq!(error.exit_code, 4, "{}", error.message);
        assert!(
            error.message.contains(auth::ONLY_HUMAN),
            "{}",
            error.message
        );
        assert_eq!(world.bytes(&world.zcode_config), before);
        // An agent's shell is refused even where a bridge is registered.
        world.speak_as_human();
        world.home.set_more("CLAUDECODE", "1");
        let error = world
            .run(IntegrateArgs {
                tools: vec!["zcode".to_string()],
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap_err();
        assert_eq!(error.exit_code, 4, "{}", error.message);
        world.home.set_more("CLAUDECODE", "");
        // The human's own channel: allowed.
        let code = world
            .run(IntegrateArgs {
                tools: vec!["zcode".to_string()],
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(code, 0, "{:?}", world.err);
        assert!(
            world
                .out
                .iter()
                .any(|line| line.contains("it held only harness hooks")),
            "{:?}",
            world.out
        );
        assert!(
            !world.zcode_config.exists(),
            "an empty config file would be the only trace left"
        );
    }

    // --- project scope -----------------------------------------------------------------------

    #[test]
    fn shared_hooks_are_portable_and_silent_where_harness_is_missing() {
        let mut world = World::new("integ-project");
        let repo = adopted_repo(&mut world, "repo");
        world.integrate_scope(&["claude"], "project");
        let data = util::read_json(&repo.join(".claude").join("settings.json"))
            .unwrap()
            .unwrap();
        let mut commands = Vec::new();
        for groups in data["hooks"].as_object().unwrap().values() {
            for group in groups.as_array().unwrap() {
                for hook in group["hooks"].as_array().unwrap() {
                    commands.push(hook["command"].as_str().unwrap().to_string());
                }
            }
        }
        assert_eq!(commands.len(), 8);
        for command in &commands {
            assert!(
                command.starts_with("if command -v harness >/dev/null 2>&1; then harness hook "),
                "{command}"
            );
            assert!(
                !command.contains(world.home.dir.path().to_str().unwrap()),
                "a shared file must not name a path on one machine"
            );
        }
        assert!(
            !git_status_clean(&repo),
            "a wired shared file is uncommitted work, which is exactly why --scope local exists"
        );
        world.speak_as_human();
        world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                scope: "project".to_string(),
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert!(
            git_status_clean(&repo),
            "nothing of ours is left in the repository"
        );
    }

    #[test]
    fn the_contract_lands_in_agents_md_and_claude_md_imports_it() {
        let mut world = World::new("integ-import");
        let repo = adopted_repo(&mut world, "repo");
        world.integrate_scope(&["claude"], "project");
        let agents = fs::read_to_string(repo.join("AGENTS.md")).unwrap();
        assert!(agents.contains(BLOCK_BEGIN));
        assert_eq!(
            fs::read_to_string(repo.join("CLAUDE.md")).unwrap(),
            format!("{BLOCK_BEGIN}\n@AGENTS.md\n{BLOCK_END}\n"),
            "the import is harness's own line, between its markers"
        );
    }

    #[test]
    fn a_claude_md_that_is_agents_md_gets_no_import_of_itself() {
        let mut world = World::new("integ-samelink");
        let repo = adopted_repo(&mut world, "repo");
        fs::write(repo.join("AGENTS.md"), "# Project rules\n").unwrap();
        symlink("AGENTS.md", repo.join("CLAUDE.md")).unwrap();
        world.integrate_scope(&["claude"], "project");
        let text = fs::read_to_string(repo.join("AGENTS.md")).unwrap();
        assert!(!text.contains("@AGENTS.md"));
        assert_eq!(text.matches(BLOCK_BEGIN).count(), 1);
        assert!(repo.join("CLAUDE.md").is_symlink());
    }

    /// `AGENTS.md -> docs/agent-guidance/ENTRY.md`, both in git: the contract would land in the
    /// project's own tracked document (#42).
    fn tracked_symlinked_agents_md(world: &mut World, name: &str, commit: bool) -> PathBuf {
        let repo = adopted_repo(world, name);
        fs::create_dir_all(repo.join("docs")).unwrap();
        fs::write(repo.join("docs/ENTRY.md"), "# entry\n").unwrap();
        symlink("docs/ENTRY.md", repo.join("AGENTS.md")).unwrap();
        if commit {
            git(&repo, &["add", "-A"]);
            git(
                &repo,
                &[
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=t@x.invalid",
                    "commit",
                    "-q",
                    "-m",
                    "tracked entry",
                ],
            );
        }
        repo
    }

    #[test]
    fn a_symlink_to_a_tracked_file_is_left_alone_and_the_dry_run_says_so() {
        let mut world = World::new("integ-symlink-tracked");
        let repo = tracked_symlinked_agents_md(&mut world, "repo", true);
        world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                scope: "project".to_string(),
                dry_run: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert!(
            world
                .out
                .iter()
                .any(|line| line.contains("would be left alone")
                    && line.contains("tracked file")
                    && line.contains("docs/ENTRY.md")),
            "the dry run names the tracked file it will not rewrite: {:?}",
            world.out
        );
        let code = world.integrate_scope(&["claude"], "project");
        assert_ne!(code, 0, "{:?} {:?}", world.out, world.err);
        assert!(
            world
                .err
                .iter()
                .any(|line| line.contains("tracked file") && line.contains("docs/ENTRY.md")),
            "{:?}",
            world.err
        );
        assert_eq!(
            fs::read_to_string(repo.join("docs/ENTRY.md")).unwrap(),
            "# entry\n"
        );
        assert!(repo.join("AGENTS.md").is_symlink());
        assert!(
            git_status_clean(&repo),
            "nothing of ours was written into the repository"
        );
    }

    #[test]
    fn a_symlink_to_an_untracked_file_is_still_written() {
        let mut world = World::new("integ-symlink-untracked");
        let repo = tracked_symlinked_agents_md(&mut world, "repo", false);
        assert_eq!(world.integrate_scope(&["claude"], "project"), 0);
        assert!(fs::read_to_string(repo.join("docs/ENTRY.md"))
            .unwrap()
            .contains(BLOCK_BEGIN));
    }

    #[test]
    fn a_tracked_agents_md_that_is_a_regular_file_still_gets_the_contract() {
        let mut world = World::new("integ-tracked-regular");
        let repo = adopted_repo(&mut world, "repo");
        fs::write(repo.join("AGENTS.md"), "# Project rules\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=t@x.invalid",
                "commit",
                "-q",
                "-m",
                "tracked rules",
            ],
        );
        assert_eq!(world.integrate_scope(&["claude"], "project"), 0);
        let text = fs::read_to_string(repo.join("AGENTS.md")).unwrap();
        assert!(text.contains(BLOCK_BEGIN));
        assert!(text.starts_with("# Project rules\n"));
    }

    #[test]
    fn an_import_the_project_wrote_itself_means_harness_adds_none_and_takes_none() {
        for own in [
            "@AGENTS.md\n".to_string(),
            "# Rules\n\n@./AGENTS.md  \n".to_string(),
            "# Rules\r\n@AGENTS.md\r\n".to_string(),
        ] {
            let mut world = World::new("integ-ownimport");
            let repo = adopted_repo(&mut world, "repo");
            fs::write(repo.join("CLAUDE.md"), &own).unwrap();
            git(&repo, &["add", "-A"]);
            git(
                &repo,
                &[
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=t@x.invalid",
                    "commit",
                    "-q",
                    "-m",
                    "own import",
                ],
            );
            world.integrate_scope(&["claude"], "project");
            assert_eq!(fs::read_to_string(repo.join("CLAUDE.md")).unwrap(), own);
            world.speak_as_human();
            world
                .run(IntegrateArgs {
                    tools: vec!["claude".to_string()],
                    scope: "project".to_string(),
                    remove: true,
                    ..IntegrateArgs::default()
                })
                .unwrap();
            assert_eq!(fs::read_to_string(repo.join("CLAUDE.md")).unwrap(), own);
            assert!(git_status_clean(&repo));
        }
    }

    #[test]
    fn dsh_and_other_contract_tools_share_one_block() {
        let mut world = World::new("integ-shared");
        let repo = adopted_repo(&mut world, "repo");
        world.integrate_scope(&["dsh", "qoder", "zcode", "minimax", "codex"], "project");
        let text = fs::read_to_string(repo.join("AGENTS.md")).unwrap();
        assert_eq!(text.matches(BLOCK_BEGIN).count(), 1);
        assert!(repo
            .join(".qoder")
            .join("rules")
            .join("harness.md")
            .is_file());
    }

    #[test]
    fn project_scope_needs_an_adopted_repository() {
        let mut world = World::new("integ-bare");
        let repo = world.home.dir.path().join("bare");
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        world
            .home
            .set_more("HARNESS_PROJECT", repo.to_str().unwrap());
        let error = world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                scope: "project".to_string(),
                ..IntegrateArgs::default()
            })
            .unwrap_err();
        assert!(error.message.contains("harness init"), "{}", error.message);
    }

    #[test]
    fn nothing_harness_made_is_left_in_the_repository() {
        let mut world = World::new("integ-traces");
        let repo = adopted_repo(&mut world, "repo");
        fs::create_dir_all(repo.join(".claude")).unwrap();
        fs::write(
            repo.join(".claude").join("settings.json"),
            "{\n  \"permissions\": {\"allow\": [\"Bash(make test)\"]}\n}\n",
        )
        .unwrap();
        git(&repo, &["add", "-A"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=t@x.invalid",
                "commit",
                "-q",
                "-m",
                "own settings",
            ],
        );
        let files = || -> Vec<String> {
            let mut found: Vec<String> = walkdir(&repo, &repo);
            found.retain(|name| !name.starts_with(".git/"));
            found.sort();
            found
        };
        let before = files();
        world.integrate_scope(&["claude", "codex", "qoder"], "project");
        assert!(repo
            .join(".harness")
            .join("local")
            .join("backups")
            .join("settings.json.harness-backup")
            .is_file());
        assert!(repo
            .join(".qoder")
            .join("rules")
            .join("harness.md")
            .is_file());
        world.speak_as_human();
        world
            .run(IntegrateArgs {
                tools: vec![
                    "claude".to_string(),
                    "codex".to_string(),
                    "qoder".to_string(),
                ],
                scope: "project".to_string(),
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(
            files(),
            before,
            "no backup, no .codex, no .qoder/rules, no empty .harness/local"
        );
        assert!(git_status_clean(&repo));
    }

    fn walkdir(root: &Path, base: &Path) -> Vec<String> {
        let mut found = Vec::new();
        for entry in fs::read_dir(root).unwrap().flatten() {
            let path = entry.path();
            let name = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if path.is_dir() {
                found.push(format!("{name}/"));
                found.extend(walkdir(&path, base));
            } else {
                found.push(name);
            }
        }
        found
    }

    // --- the git exclusion of --scope local --------------------------------------------------

    fn exclude_file(repo: &Path) -> PathBuf {
        let file = repo.join(git(repo, &["rev-parse", "--git-path", "info/exclude"]).trim());
        // Git makes `info/` from its template, and there is none for the tests.
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        file
    }

    #[test]
    fn local_hooks_leave_the_checkout_clean_for_the_definition_of_done() {
        let mut world = World::new("integ-local");
        let repo = adopted_repo(&mut world, "repo");
        let exclude = exclude_file(&repo);
        fs::write(&exclude, b"# my own\n*.log\n").unwrap();
        world.integrate_scope(&["claude"], "local");
        assert!(repo.join(".claude").join("settings.local.json").is_file());
        assert_eq!(
            fs::read(&exclude).unwrap(),
            b"# my own\n*.log\n\n# harness:begin\n/.claude/settings.local.json\n# harness:end\n"
                .to_vec()
        );
        assert!(git_status_clean(&repo));
        world.speak_as_human();
        world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                scope: "local".to_string(),
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(fs::read(&exclude).unwrap(), b"# my own\n*.log\n".to_vec());
        assert!(!repo.join(".claude").exists());
        assert!(git_status_clean(&repo));
    }

    #[test]
    fn remove_takes_exactly_our_exclusion_lines_out() {
        for own in [
            b"# my own\n*.log\n".to_vec(),
            b"*.log".to_vec(),
            b"".to_vec(),
        ] {
            let mut world = World::new("integ-exclude");
            let repo = adopted_repo(&mut world, "repo");
            let exclude = exclude_file(&repo);
            fs::write(&exclude, &own).unwrap();
            world.integrate_scope(&["claude"], "local");
            assert!(git_status_clean(&repo));
            world.speak_as_human();
            world
                .run(IntegrateArgs {
                    tools: vec!["claude".to_string()],
                    scope: "local".to_string(),
                    remove: true,
                    ..IntegrateArgs::default()
                })
                .unwrap();
            assert_eq!(fs::read(&exclude).unwrap(), own);
            assert!(!repo.join(".claude").exists());
        }
    }

    #[test]
    fn an_exclude_file_harness_had_to_create_goes_again() {
        let mut world = World::new("integ-exclude-dir");
        let repo = adopted_repo(&mut world, "repo");
        let exclude = exclude_file(&repo);
        fs::remove_dir_all(exclude.parent().unwrap()).unwrap();
        world.integrate_scope(&["claude"], "local");
        assert!(git_status_clean(&repo));
        world.speak_as_human();
        world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                scope: "local".to_string(),
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert!(
            !exclude.parent().unwrap().exists(),
            "the info/ directory harness made goes again"
        );
    }

    #[test]
    fn a_file_git_already_ignores_gets_no_exclusion() {
        let mut world = World::new("integ-ignored");
        let repo = adopted_repo(&mut world, "repo");
        fs::write(repo.join(".gitignore"), ".claude/settings.local.json\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=t@x.invalid",
                "commit",
                "-q",
                "-m",
                "ignore the local settings",
            ],
        );
        let exclude = exclude_file(&repo);
        fs::write(&exclude, b"*.log\n").unwrap();
        world.integrate_scope(&["claude"], "local");
        assert!(world.out.iter().all(|line| !line.contains("exclusion")));
        assert_eq!(fs::read(&exclude).unwrap(), b"*.log\n".to_vec());
        assert!(git_status_clean(&repo));
    }

    #[test]
    fn outside_git_there_is_nothing_to_exclude_and_nothing_to_say() {
        let mut world = World::new("integ-plain");
        let plain = world.home.dir.path().join("plain");
        fs::create_dir_all(plain.join(".harness")).unwrap();
        fs::write(
            plain.join(".harness/project.toml"),
            "[project]\nid = \"plain\"\n",
        )
        .unwrap();
        world
            .home
            .set_more("HARNESS_PROJECT", plain.to_str().unwrap());
        world.integrate_scope(&["claude"], "local");
        assert!(plain.join(".claude").join("settings.local.json").is_file());
        assert!(world.out.iter().all(|line| !line.contains("exclusion")));
        world.speak_as_human();
        world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                scope: "local".to_string(),
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert!(!plain.join(".claude").exists());
    }

    #[test]
    fn a_project_below_the_top_of_the_repository_excludes_its_own_path() {
        let mut world = World::new("integ-nested");
        let repo = adopted_repo(&mut world, "repo");
        let nested = repo.join("services").join("api[v2]");
        fs::create_dir_all(nested.join(".harness")).unwrap();
        fs::write(
            nested.join(".harness/project.toml"),
            "[project]\nid = \"nested\"\n",
        )
        .unwrap();
        git(&repo, &["add", "-A"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=t@x.invalid",
                "commit",
                "-q",
                "-m",
                "a project inside the repository",
            ],
        );
        let exclude = exclude_file(&repo);
        fs::write(&exclude, b"").unwrap();
        world
            .home
            .set_more("HARNESS_PROJECT", nested.to_str().unwrap());
        world.integrate_scope(&["claude"], "local");
        assert!(nested.join(".claude").join("settings.local.json").is_file());
        let text = String::from_utf8_lossy(&fs::read(&exclude).unwrap()).into_owned();
        assert!(
            text.contains("\n/services/api\\[v2]/.claude/settings.local.json\n"),
            "{text}"
        );
        assert!(git_status_clean(&repo));
        world.speak_as_human();
        world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                scope: "local".to_string(),
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(fs::read(&exclude).unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn linked_worktrees_share_the_exclusion_until_the_last_one_lets_go() {
        let mut world = World::new("integ-worktree");
        let repo = adopted_repo(&mut world, "repo");
        let exclude = exclude_file(&repo);
        fs::write(&exclude, b"*.log\n").unwrap();
        let other = world.home.dir.path().join("second-checkout");
        // A linked worktree needs a commit to check out; the adopted repo has one.
        let (code, _out, err) = util::git(
            &repo,
            &["worktree", "add", "-q", "--detach", other.to_str().unwrap()],
        );
        assert_eq!(code, 0, "{err}");
        assert_eq!(
            util::realpath(&exclude_file(&other)),
            util::realpath(&exclude),
            "linked worktrees read one exclude file"
        );
        world
            .home
            .set_more("HARNESS_PROJECT", repo.to_str().unwrap());
        world.integrate_scope(&["claude"], "local");
        world
            .home
            .set_more("HARNESS_PROJECT", other.to_str().unwrap());
        world.integrate_scope(&["claude"], "local");
        let count = String::from_utf8_lossy(&fs::read(&exclude).unwrap())
            .matches(EXCLUDE_BEGIN)
            .count();
        assert_eq!(count, 1, "one exclusion for both checkouts");
        world.speak_as_human();
        world
            .home
            .set_more("HARNESS_PROJECT", repo.to_str().unwrap());
        let code = world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                scope: "local".to_string(),
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(code, 0);
        assert!(world.out.iter().any(|line| line.contains(&format!(
            "{} still holds harness hooks",
            other.join(".claude").join("settings.local.json").display()
        ))));
        assert!(!repo.join(".claude").exists());
        world
            .home
            .set_more("HARNESS_PROJECT", other.to_str().unwrap());
        world
            .run(IntegrateArgs {
                tools: vec!["claude".to_string()],
                scope: "local".to_string(),
                remove: true,
                ..IntegrateArgs::default()
            })
            .unwrap();
        assert_eq!(fs::read(&exclude).unwrap(), b"*.log\n".to_vec());
    }

    // --- doctor's inputs ---------------------------------------------------------------------

    #[test]
    fn doctor_rows_say_wired_only_when_it_is() {
        let mut world = World::new("integ-doctor");
        world.integrate(&["claude"]);
        let rows = status_rows(None);
        let claude = rows.iter().find(|row| row.item.name == "claude").unwrap();
        let wired = wiring(&claude.item, &claude.states);
        assert_eq!(wired.get("user").map(String::as_str), Some("wired"));
        let codex = rows.iter().find(|row| row.item.name == "codex").unwrap();
        assert!(
            wiring(&codex.item, &codex.states).is_empty(),
            "nothing wired, nothing claimed"
        );
        fs::remove_file(&world.memory).unwrap();
        let rows = status_rows(None);
        let claude = rows.iter().find(|row| row.item.name == "claude").unwrap();
        assert_eq!(
            wiring(&claude.item, &claude.states)
                .get("user")
                .map(String::as_str),
            Some("partial"),
            "hooks in and contract out is partial, not wired"
        );
    }

    #[test]
    fn an_unreadable_file_is_reported_as_unreadable_with_its_reason() {
        let world = World::new("integ-unreadable");
        fs::write(&world.memory, b"# R\xe8gles\n").unwrap(); // Latin-1, as an old editor saves it
        let rows = status_rows(None);
        let claude = rows.iter().find(|row| row.item.name == "claude").unwrap();
        let state = claude
            .states
            .iter()
            .find(|state| state.action.title().contains("CLAUDE.md"))
            .unwrap();
        assert_eq!(state.state, "unreadable");
        assert!(
            state.problem.contains("is not UTF-8 text"),
            "{}",
            state.problem
        );
    }

    // --- the notify channel ------------------------------------------------------------------

    #[test]
    fn a_foreign_notify_channel_is_left_alone() {
        let _world = World::new("integ-notify");
        let file = paths::engineer_config();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        util::atomic_write(&file, "[notify]\ncommand = \"my-own-channel\"\n", 0o600).unwrap();
        config::forget();
        let action = NotifyCommand::new("harness channel key".to_string(), "Key");
        assert_eq!(action.state().unwrap(), "foreign");
        assert_eq!(
            action.apply().unwrap(),
            "left [notify] command alone: another channel is configured"
        );
        assert_eq!(
            config::load_engineer().unwrap().notify.command,
            "my-own-channel"
        );
    }

    #[test]
    fn the_notify_channel_state_reads_engineer_toml() {
        let _world = World::new("integ-notify-state");
        let action = NotifyCommand::new("any program".to_string(), "Key");
        assert_eq!(action.state().unwrap(), "missing", "no engineer.toml yet");
        let file = paths::engineer_config();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        util::atomic_write(&file, "[notify]\ncommand = \"any program\"\n", 0o600).unwrap();
        config::forget();
        assert_eq!(action.state().unwrap(), "ok");
    }

    #[test]
    fn integrating_key_outside_a_key_workspace_changes_nothing() {
        let mut world = World::new("integ-key");
        let code = world.integrate(&["key"]);
        assert_eq!(code, 0);
        assert!(
            world
                .out
                .iter()
                .all(|line| !line.contains("notify channel")),
            "{:?}",
            world.out
        );
        assert!(config::load_engineer().unwrap().notify.command.is_empty());
    }

    #[test]
    fn integrating_key_inside_a_key_workspace_offers_the_notify_channel() {
        let mut world = World::new("integ-key-inside");
        let bin = world.user.join("bin2");
        fs::create_dir_all(&bin).unwrap();
        let tool = bin.join("happyclaw-tool");
        fs::write(&tool, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        world.home.set_more("HAPPYCLAW_WORKSPACE_IPC", "1");
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        world.home.set_more("PATH", &path);
        let rows = plan(&["key"], "", None).unwrap();
        assert_eq!(rows.len(), 1);
        let actions = &rows[0].actions;
        assert_eq!(actions.len(), 1, "the notify channel is the one action");
        assert_eq!(
            actions[0].title(),
            format!(
                "notify channel (Key) in {}",
                short(&paths::engineer_config())
            )
        );
        assert_eq!(actions[0].state().unwrap(), "missing");
        // Writing it is `config::set_value`'s move (another lane lands it this wave); the state
        // machine around it is what this module owns.
    }

    // --- the Key channel adapter -------------------------------------------------------------

    /// A `happyclaw-tool` that notes its arguments and swallows what it is given: the workspace's
    /// message tool, as far as the channel can tell.
    fn workspace_tool(world: &mut World, sink: &Path) {
        let bin = world.user.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let tool = bin.join("happyclaw-tool");
        fs::write(
            &tool,
            format!(
                "#!/bin/sh\necho \"args: $*\" >> \"{}\"\ncat >> \"{}\"\n",
                sink.display(),
                sink.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        world.home.set_more("PATH", &path);
    }

    #[test]
    fn the_key_channel_hands_the_event_to_the_workspace_tool() {
        let mut world = World::new("integ-channel");
        let sink = world.user.join("sent.txt");
        workspace_tool(&mut world, &sink);
        let event = json!({
            "kind": "approval",
            "title": "Approval needed: Real money moves (refund)",
            "urgent": true,
            "body": "Refund order 12\n\nApprove: harness auth approve R-20260101-abcdef",
            "engineer_name": "Ada",
            "project": "shop",
            "task": "T-1",
            "request": "R-20260101-abcdef",
        });
        let code = channel_key(&event);
        assert_eq!(code, 0);
        let sent = fs::read_to_string(&sink).unwrap();
        assert!(
            sent.contains("args: send_message --stdin --urgent\n"),
            "a chat nobody names: {sent}"
        );
        assert!(sent.contains("[Ada] Approval needed"), "{sent}");
        assert!(sent.contains("R-20260101-abcdef"), "{sent}");
    }

    #[test]
    fn the_key_channel_names_the_chat_a_person_reads_and_never_the_web_page() {
        // Outside a turn, the workspace's host keeps a message for the web page unless it names
        // the chat it is for. `web:<folder>` is the web page: an unnamed message goes there anyway,
        // and the host takes none to it by name.
        let cases: [(&str, &str, bool); 4] = [
            ("feishu:oc_7f3a9c", "feishu:oc_7f3a9c", true),
            ("telegram:-100123456", "telegram:-100123456", true),
            ("web:main", "", false),
            ("  ", "", false),
        ];
        for (index, (chat, named, is_named)) in cases.into_iter().enumerate() {
            let mut world = World::new(&format!("integ-channel-chat-{index}"));
            let sink = world.user.join("sent.txt");
            workspace_tool(&mut world, &sink);
            world.home.set_more("HAPPYCLAW_CHAT_JID", chat);
            let event =
                json!({ "title": "Stalled: waiting for the registry", "engineer_name": "Ada" });
            assert_eq!(channel_key(&event), 0);
            let sent = fs::read_to_string(&sink).unwrap();
            let wanted = if is_named {
                format!("args: send_message --stdin --channel {named}\n")
            } else {
                "args: send_message --stdin\n".to_string()
            };
            assert!(sent.contains(&wanted), "{chat:?}: {sent}");
        }
    }
    // --- what a cut-off child is told it was given (#442) ----------------------------------------

    /// `run_with_stdin` formatted its budget with `timeout.as_secs()`, the expression #434 removed
    /// from `util::run_timed`: every sub-second budget read as "0 seconds", so a caller given 300 ms
    /// was told it was given none. The "timed out after " opening stays, so this wording keeps step
    /// with `util::run_timed`, whose message `upkeep::lockfiles` reads to tell a git call that ran out
    /// of time from one that failed.
    #[test]
    fn a_cut_off_child_is_told_how_long_its_budget_really_was() {
        // A concurrent fixture can leave only its own tool on PATH between these five calls.
        let _env = crate::testutil::Env::set(&[("PATH", "/usr/bin:/bin")]);
        let sleeper = util::strings(&["sleep", "600"]);
        let why = run_with_stdin(&sleeper, b"", Duration::from_millis(300)).unwrap_err();
        assert_eq!(why, "timed out after 300ms");

        let why = run_with_stdin(&sleeper, b"", Duration::from_millis(1500)).unwrap_err();
        assert_eq!(why, "timed out after 1.5s");

        for budget in [
            Duration::from_millis(1),
            Duration::from_millis(300),
            Duration::from_secs(1),
        ] {
            let why = run_with_stdin(&sleeper, b"", budget).unwrap_err();
            assert!(why.starts_with("timed out after "), "{budget:?}: {why}");
            assert!(
                !why.contains("after 0 "),
                "{budget:?} was reported as no budget at all: {why}"
            );
        }
    }

    #[test]
    fn a_hook_is_told_the_timeout_its_tool_gives_it() {
        for spec in &CLAUDE_EVENTS {
            assert_eq!(
                hook_timeout("claude", spec.event),
                spec.timeout_s,
                "{}",
                spec.event
            );
        }
        for spec in &CODEX_EVENTS {
            assert_eq!(
                hook_timeout("codex", spec.event),
                spec.timeout_s,
                "{}",
                spec.event
            );
        }
        for spec in &ZCODE_EVENTS {
            assert_eq!(
                hook_timeout("zcode", spec.event),
                spec.timeout_s,
                "{}",
                spec.event
            );
        }
        // A tool that speaks Claude Code's dialect gets Claude Code's numbers.
        assert_eq!(hook_timeout("grok", "pre-tool"), 15);
        assert_eq!(hook_timeout("codebuddy", "stop"), 120);
        // An event this tool's table does not wire: the shortest any tool gives it.
        assert_eq!(hook_timeout("zcode", "session-end"), 3);
        assert_eq!(hook_timeout("codex", "pre-compact"), 15);
        // An event no tool wires: the shortest in this tool's table.
        assert_eq!(hook_timeout("claude", "permission-request"), 10);
        assert_eq!(hook_timeout("codex", "permission-request"), 3);
        assert_eq!(hook_timeout("zcode", "permission-request"), 10);
        // Whatever the event, the hook answers before the tool stops listening.
        for agent in ["claude", "codex", "zcode", "grok", "codebuddy"] {
            for event in crate::hooks::EVENTS {
                let host = Duration::from_secs(hook_timeout(agent, event));
                let (soft, hard) = crate::deadline::limits(host);
                assert!(
                    soft < hard && hard < host,
                    "{agent} {event}: {soft:?} {hard:?} of {host:?}"
                );
            }
        }
        // `auto` names no event until it reads its input: the borrowed adapter wires it with its own
        // timeout, which is the host's budget — never the 10 s that would be a Stop hook's answer.
        for agent in ["claude", "codex", "zcode", "grok"] {
            assert_eq!(
                hook_timeout(agent, "auto"),
                ADAPTER_HOOK_TIMEOUT_S,
                "{agent}"
            );
            assert_eq!(hook_timeout(agent, ""), ADAPTER_HOOK_TIMEOUT_S, "{agent}");
        }
        assert!(ADAPTER_HOOK_TIMEOUT_S >= hook_timeout("claude", "pre-tool"));
        assert!(ADAPTER_HOOK_TIMEOUT_S < hook_timeout("claude", "stop"));
    }

    // --- the OpenViking check is a round trip (M12, #260) ---------------------------------------

    /// `facts("openviking")` against `server`, with a scratch home that never reads the real
    /// `~/.openviking/ovcli.conf`.
    fn openviking_facts(world: &World, url: &str) -> Vec<String> {
        let file = paths::engineer_config();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        util::atomic_write(
            &file,
            &format!("[memory.openviking]\nurl = \"{url}\"\n"),
            0o600,
        )
        .unwrap();
        config::forget();
        facts("openviking")
    }

    #[test]
    fn the_openviking_check_reports_a_round_trip_that_wrote_and_found_its_fact() {
        let world = World::new("integ-ov-roundtrip");
        let mut server = crate::openviking::stand_in::Server::storing();
        let lines = openviking_facts(&world, &server.url);
        let joined = lines.join("\n");
        assert!(joined.contains("round trip: ok"), "{joined}");
        assert!(joined.contains("harness-probe-"), "{joined}");
        assert!(
            server
                .paths()
                .iter()
                .any(|path| path == "/api/v1/search/find"),
            "{:?}",
            server.paths()
        );
        server.close();
    }

    #[test]
    fn the_openviking_check_fails_against_a_healthy_server_that_stores_nothing() {
        let world = World::new("integ-ov-lost");
        let mut server = crate::openviking::stand_in::Server::start();
        let lines = openviking_facts(&world, &server.url);
        let joined = lines.join("\n");
        assert!(joined.contains("round trip: no"), "{joined}");
        assert!(
            joined.contains("the server is up but the fact did not come back"),
            "{joined}"
        );
        server.close();
    }

    #[test]
    fn the_openviking_check_fails_when_the_server_does_not_answer() {
        let world = World::new("integ-ov-down");
        let mut server = crate::openviking::stand_in::Server::start();
        let url = server.url.clone();
        server.close();
        let lines = openviking_facts(&world, &url);
        let joined = lines.join("\n");
        assert!(joined.contains("round trip: no"), "{joined}");
        assert!(joined.contains("the server did not answer"), "{joined}");
    }

    #[test]
    fn without_a_server_the_openviking_check_says_what_to_set() {
        let world = World::new("integ-ov-none");
        let file = paths::engineer_config();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        util::atomic_write(&file, "[memory.openviking]\nurl = \"\"\n", 0o600).unwrap();
        config::forget();
        let lines = facts("openviking");
        assert!(
            lines
                .iter()
                .any(|line| line.contains("not configured: set [memory.openviking] url")),
            "{lines:?}"
        );
    }
}
