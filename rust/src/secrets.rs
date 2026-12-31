//! Credentials by name (H4): an agent says which one, harness reads the value and hands it to one command.
//!
//! The human registers names in their own `policy.toml` (`[secret.<name>]`), each with the place its value is
//! kept: the system keychain, an environment variable, or a tool they already use. harness stores no value.
//! `harness secret run` reads it after the human's yes, puts it in the environment of that one process, and
//! takes it out of what the process prints. A yes becomes a *lease*: for this task, for this command, for as long as
//! the project's `[secrets]` says, unless the human said something else while the work goes on.
//!
//! This stops accidents: a value in the conversation, in a log, in a handoff. It does not stop an agent that sets
//! out to get the value, because the agent runs as the same user.
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::auth;
use crate::bail;
use crate::bundle::base64_encode;
use crate::claims;
use crate::config::SecretsConfig;
use crate::inbox;
use crate::journal;
use crate::paths::{self, Project};
use crate::tasks::{self, Task};
use crate::util::{self, HarnessError, Result};

/// A shorter value is not looked for in the output: it would take ordinary words with it.
pub const SHORTEST: usize = 8;
/// The names of the variables that hold credentials, for a harness that runs inside such a command.
pub const NAMES_ENV: &str = "HARNESS_SECRET_ENV";
const READ_TIMEOUT: Duration = Duration::from_secs(120); // the human may have to unlock it
const ONCE_MINUTES: i64 = 30;

// --- what is registered ----------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Keychain { service: String, account: String },
    Env(String),
    Command(String),
}

impl Source {
    fn parse(text: &str) -> Option<Source> {
        let (kind, rest) = text.split_once(':')?;
        let rest = rest.trim();
        if rest.is_empty() {
            return None;
        }
        match kind.trim() {
            "keychain" => {
                let (service, account) = rest.rsplit_once('/')?;
                (!service.is_empty() && !account.is_empty()).then(|| Source::Keychain {
                    service: service.to_string(),
                    account: account.to_string(),
                })
            }
            "env" => Some(Source::Env(rest.to_string())),
            "command" => Some(Source::Command(rest.to_string())),
            _ => None,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Source::Keychain { .. } => "keychain",
            Source::Env(_) => "environment (weaker: the agent can read it too)",
            Source::Command(_) => "command",
        }
    }

    /// What the human does, in their own terminal, when the value is not there.
    fn remedy(&self) -> String {
        let quoted = |text: &str| crate::shell::quote(text);
        match self {
            Source::Keychain { service, account } if cfg!(target_os = "macos") => format!(
                "security add-generic-password -U -s {} -a {} -w",
                quoted(service),
                quoted(account)
            ),
            Source::Keychain { service, account } => format!(
                "secret-tool store --label={} service {} account {}",
                quoted(&format!("{service}/{account}")),
                quoted(service),
                quoted(account)
            ),
            Source::Env(name) => {
                format!("export {name}=...   (then start the agent from that shell)")
            }
            Source::Command(line) => format!("{line}   (and sign in if it asks)"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Secret {
    pub name: String,
    pub from: Source,
    pub env: String,
    pub purpose: String,
    pub production: bool,
}

fn is_variable(text: &str) -> bool {
    !text.starts_with(|c: char| c.is_ascii_digit())
        && !text.is_empty()
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The credentials `policy.toml` registers, and what is wrong with the ones it does not.
pub fn parse(policy: &Value) -> (Vec<Secret>, Vec<String>) {
    let (mut found, mut problems) = (Vec::new(), Vec::new());
    let table = match policy.get("secret") {
        None => return (found, problems),
        Some(Value::Object(table)) => table,
        Some(_) => {
            return (
                found,
                vec!["policy.toml: write each credential as [secret.<name>]".to_string()],
            )
        }
    };
    for (name, raw) in table {
        let mut wrong = |why: &str| problems.push(format!("policy.toml: [secret.{name}] {why}"));
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        {
            wrong("a name is letters, digits, `-`, `_` and `.`");
            continue;
        }
        let text = |key: &str| {
            raw.get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string()
        };
        let Some(from) = Source::parse(&text("from")) else {
            wrong("from is keychain:<service>/<account>, env:<NAME> or command:<command>");
            continue;
        };
        let env = match text("env") {
            given if !given.is_empty() => given,
            _ => name.to_uppercase().replace(['-', '.'], "_"),
        };
        if !is_variable(&env) {
            wrong("env is the name of a variable");
            continue;
        }
        let production = match raw.get("production") {
            None => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => {
                // Read as the stricter one: a typo must not take a production credential off its line.
                wrong("production is true or false; taken as true");
                true
            }
        };
        found.push(Secret {
            name: name.clone(),
            from,
            env,
            purpose: text("purpose"),
            production,
        });
    }
    (found, problems)
}

/// A tripwire for each credential: reading it where it is kept would put it into the session.
pub fn rules(secrets: &[Secret]) -> Vec<Value> {
    let literal = |text: &str| regex::escape(text);
    secrets
        .iter()
        .filter_map(|secret| {
            let command = match &secret.from {
                Source::Env(_) => return None, // the agent has it already
                Source::Keychain { service, account } => format!(
                    r"^(?:security\s+find-(?:generic|internet)-password\b(?=.*\s-[a-z]*[gw][a-z]*\b)|secret-tool\s+lookup\b)(?=.*\s'?{}'?(?:\s|$))(?=.*\s'?{}'?(?:\s|$))",
                    literal(service),
                    literal(account)
                ),
                Source::Command(line) => {
                    format!(r"^{}(?:\s|$)", literal(&crate::shell::parse(line, "", None).first()?.text()))
                }
            };
            Some(json!({
                "id": format!("secret.{}", secret.name),
                "scenario": if secret.production { "exposure" } else { "owner-decision" },
                "scope": "credential-read",
                "reason": format!(
                    "Printing a credential into this session. `harness secret run --use {} -- <command>` uses it unseen.",
                    secret.name
                ),
                "command": command,
            }))
        })
        .collect()
}

pub fn registered() -> (Vec<Secret>, Vec<String>) {
    let mut problems = Vec::new();
    let policy = Value::Object(auth::read_policy_file(&paths::policy_file(), &mut problems));
    let (found, wrong) = parse(&policy);
    problems.extend(wrong);
    (found, problems)
}

pub fn named(name: &str) -> Result<Secret> {
    let (all, problems) = registered();
    if let Some(found) = all.iter().find(|secret| secret.name == name) {
        return Ok(found.clone());
    }
    if let Some(problem) = problems
        .iter()
        .find(|problem| problem.contains(&format!("[secret.{name}]")))
    {
        bail!("{problem}");
    }
    let known: Vec<&str> = all.iter().map(|secret| secret.name.as_str()).collect();
    bail!(
        "no credential is registered as {name} (known: {}). The human registers it: [secret.{name}] with from, env and \
         purpose, in `harness auth policy --edit` in their own terminal. The value never goes into the conversation",
        if known.is_empty() { "none".to_string() } else { known.join(", ") }
    )
}

// --- reading the value -----------------------------------------------------------------------------------

/// The value, held for as long as the command runs. It has no `Debug` and is never serialized.
pub struct Held {
    pub name: String,
    pub env: String,
    value: Vec<u8>,
}

impl Held {
    pub fn too_short(&self) -> bool {
        self.value.len() < SHORTEST
    }
}

fn missing(secret: &Secret, why: &str) -> HarnessError {
    HarnessError::new(format!(
        "the credential {} could not be read: {why}. Ask the human to run this in their own terminal:\n    {}\n\
         Do not ask for the value here: nobody pastes a credential into the conversation",
        secret.name,
        secret.from.remedy()
    ))
}

/// Read a credential from where the human keeps it.
pub fn fetch(secret: &Secret) -> Result<Held> {
    let here = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let argv = match &secret.from {
        Source::Env(name) => {
            let value = std::env::var_os(name).unwrap_or_default().into_vec();
            if value.is_empty() {
                return Err(missing(
                    secret,
                    &format!("{name} is not set where the agent runs"),
                ));
            }
            return held(secret, value);
        }
        Source::Keychain { service, account } if cfg!(target_os = "macos") => util::strings(&[
            "security",
            "find-generic-password",
            "-s",
            service,
            "-a",
            account,
            "-w",
        ]),
        Source::Keychain { service, account } => util::strings(&[
            "secret-tool",
            "lookup",
            "service",
            service,
            "account",
            account,
        ]),
        Source::Command(line) => util::strings(&["sh", "-c", line]),
    };
    // What the tool printed is never repeated, not even its errors: it may hold the value.
    let mut got = util::capture_raw(&argv, &here, READ_TIMEOUT, &[]);
    if got.code == 127 {
        return Err(missing(
            secret,
            &format!("`{}` could not be started, or took too long", argv[0]),
        ));
    }
    if got.code != 0 {
        return Err(missing(
            secret,
            &format!(
                "its {} answered with exit code {}",
                secret.from.kind(),
                got.code
            ),
        ));
    }
    while matches!(got.out.last(), Some(b'\n' | b'\r')) {
        got.out.pop();
    }
    if got.out.is_empty() {
        return Err(missing(secret, "it is empty"));
    }
    held(secret, got.out)
}

fn held(secret: &Secret, value: Vec<u8>) -> Result<Held> {
    if value.contains(&0) {
        return Err(missing(
            secret,
            "it holds a NUL byte, which no environment variable can carry",
        ));
    }
    Ok(Held {
        name: secret.name.clone(),
        env: secret.env.clone(),
        value,
    })
}

// --- taking it out of the output ---------------------------------------------------------------------------

/// Replaces credentials in a stream, however the stream is cut into pieces.
pub struct Redactor {
    /// Longest first, each with what stands in its place.
    patterns: Vec<(Vec<u8>, Vec<u8>)>,
    starts: [bool; 256],
    held: Vec<u8>,
}

fn percent(value: &[u8], keep: &str, upper: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for byte in value {
        if byte.is_ascii_alphanumeric() || keep.as_bytes().contains(byte) {
            out.push(*byte);
        } else if upper {
            out.extend(format!("%{byte:02X}").bytes());
        } else {
            out.extend(format!("%{byte:02x}").bytes());
        }
    }
    out
}

/// The spellings of `value` that are looked for: as it is, and in Base64, hexadecimal, URL and JSON form.
fn spellings(value: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![value.to_vec()];
    for before in 0..3usize {
        // Base64 depends on what stands in front: `user:value` encodes the value three ways. Only the characters
        // that the value alone decides are looked for.
        let mut bytes = vec![0u8; before];
        bytes.extend_from_slice(value);
        let encoded = base64_encode(&bytes);
        let core = &encoded[(before * 8).div_ceil(6)..bytes.len() * 8 / 6];
        out.push(core.bytes().collect());
        out.push(core.replace('+', "-").replace('/', "_").into_bytes());
    }
    let hex: String = value.iter().map(|byte| format!("{byte:02x}")).collect();
    out.push(hex.to_uppercase().into_bytes());
    out.push(hex.into_bytes());
    for keep in ["-_.~", "-_.!~*'()", "-_.~/"] {
        out.push(percent(value, keep, true));
        out.push(percent(value, keep, false));
    }
    if let Ok(text) = std::str::from_utf8(value) {
        let quoted = Value::String(text.to_string()).to_string();
        out.push(quoted[1..quoted.len() - 1].bytes().collect());
    }
    out
}

/// The parts of a value that give it away on their own: the lines of a key, the password in a connection string.
fn parts(value: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![value.to_vec()];
    out.extend(
        value
            .split(|byte| *byte == b'\n')
            .map(|line| line.trim_ascii().to_vec()),
    );
    if let Some((_, rest)) = std::str::from_utf8(value)
        .ok()
        .and_then(|text| text.split_once("://"))
    {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        // A password may hold an unescaped `/` or `@`: the last `@` ends it.
        for area in [authority, rest] {
            if let Some((_, password)) = area
                .rsplit_once('@')
                .and_then(|(user, _)| user.split_once(':'))
            {
                out.push(password.as_bytes().to_vec());
                out.push(unpercent(password));
            }
        }
    }
    out.retain(|part| part.len() >= SHORTEST);
    out
}

fn unpercent(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let code = bytes
            .get(at + 1..at + 3)
            .and_then(|two| std::str::from_utf8(two).ok());
        match code
            .filter(|_| bytes[at] == b'%')
            .and_then(|two| u8::from_str_radix(two, 16).ok())
        {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    out
}

impl Redactor {
    pub fn new(secrets: &[Held]) -> Redactor {
        let mut patterns: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        for secret in secrets {
            for part in parts(&secret.value) {
                for spelling in spellings(&part) {
                    patterns.push((spelling, format!("[secret:{}]", secret.name).into_bytes()));
                }
            }
        }
        patterns.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        patterns.dedup_by(|a, b| a.0 == b.0);
        let mut starts = [false; 256];
        for (pattern, _) in &patterns {
            starts[pattern[0] as usize] = true;
        }
        Redactor {
            patterns,
            starts,
            held: Vec::new(),
        }
    }

    /// For a harness that runs inside `harness secret run`: the variables it was told hold credentials.
    pub fn inherited() -> Redactor {
        let names = std::env::var(NAMES_ENV).unwrap_or_default();
        let held: Vec<Held> = names
            .split(',')
            .filter_map(|pair| pair.split_once('='))
            .filter_map(|(env, name)| {
                let value = std::env::var_os(env)?.into_vec();
                Some(Held {
                    name: name.to_string(),
                    env: env.to_string(),
                    value,
                })
            })
            .collect();
        Redactor::new(&held)
    }

    /// What can be passed on now. An end that may be the start of a credential waits for the next piece.
    pub fn push(&mut self, piece: &[u8]) -> Vec<u8> {
        if self.patterns.is_empty() {
            return piece.to_vec();
        }
        self.held.extend_from_slice(piece);
        self.scan(false)
    }

    pub fn finish(&mut self) -> Vec<u8> {
        self.scan(true)
    }

    fn scan(&mut self, last: bool) -> Vec<u8> {
        let text = std::mem::take(&mut self.held);
        let mut out = Vec::with_capacity(text.len());
        let mut at = 0;
        'next: while at < text.len() {
            if self.starts[text[at] as usize] {
                let rest = &text[at..];
                for (pattern, instead) in &self.patterns {
                    if rest.starts_with(pattern) {
                        out.extend_from_slice(instead);
                        at += pattern.len();
                        continue 'next;
                    }
                    if !last && pattern.starts_with(rest) {
                        self.held = rest.to_vec();
                        return out;
                    }
                }
            }
            out.push(text[at]);
            at += 1;
        }
        out
    }

    fn whole(&mut self, text: &str) -> String {
        let mut out = self.push(text.as_bytes());
        out.extend(self.finish());
        String::from_utf8_lossy(&out).into_owned()
    }
}

// --- how long and how wide -----------------------------------------------------------------------------------

/// What a yes is good for: `once`, `task`, `today`, a duration or a time; and one command or any.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Terms {
    pub lasts: String,
    pub any: bool,
}

impl Terms {
    fn read(lasts: &str, commands: &str) -> Result<Terms> {
        let any = match commands.trim() {
            "one" => false,
            "any" => true,
            other => bail!("{other}: which commands is `one` (this one) or `any` (of this task)"),
        };
        let lasts = lasts.trim().to_lowercase();
        if !matches!(lasts.as_str(), "once" | "task" | "today") {
            util::parse_when(&lasts, None).map_err(|_| {
                HarnessError::new(format!("{lasts}: say once, task, today, 2h or 18:30"))
            })?;
        }
        Ok(Terms { lasts, any })
    }

    fn baseline(config: &SecretsConfig) -> Result<Terms> {
        Terms::read(&config.lasts, &config.commands).map_err(|error| {
            HarnessError::new(format!("project.toml: [secrets] {}", error.message))
        })
    }

    /// When it ends, counted from the yes. None: with the task.
    fn until(&self, from: util::Moment) -> Result<Option<util::Moment>> {
        Ok(match self.lasts.as_str() {
            "task" => None,
            "once" => Some(from + chrono::TimeDelta::minutes(ONCE_MINUTES)),
            "today" => Some(util::parse_when("00:00", Some(from))?),
            other => Some(util::parse_when(other, Some(from))?),
        })
    }

    fn wider_than(&self, other: &Terms, now: util::Moment) -> Result<bool> {
        let once = |terms: &Terms| terms.lasts == "once";
        let longer = match (self.until(now)?, other.until(now)?) {
            _ if once(self) => false,
            _ if once(other) => true,
            (_, None) => false,
            (None, Some(_)) => true,
            (Some(mine), Some(theirs)) => mine > theirs,
        };
        Ok(longer || (self.any && !other.any))
    }

    pub fn describe(&self) -> String {
        let lasts = match self.lasts.as_str() {
            "once" => "this one time".to_string(),
            "task" => "until the task closes".to_string(),
            "today" => "until the end of today, or until the task closes".to_string(),
            other => format!("for {other}, or until the task closes"),
        };
        format!(
            "{lasts}, for {}",
            if self.any {
                "any command of this task"
            } else {
                "this command only"
            }
        )
    }
}

// --- the leases ------------------------------------------------------------------------------------------------

/// One yes of the human's, as long as it holds. No value and nothing derived from one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lease {
    pub secret: String,
    pub place: String,
    pub task: String,
    /// The fingerprint of the command it is for; empty for any.
    pub command: String,
    /// '' when it ends with the task.
    pub until: String,
    pub once: bool,
    /// The request the human approved, and the message that changed its terms.
    pub by: String,
    /// The high-risk change the human knew of when they said yes.
    pub risk: String,
    pub at: String,
}

impl Lease {
    fn live(&self, now: util::Moment) -> bool {
        self.until.is_empty() || util::parse_iso(&self.until).is_ok_and(|end| now < end)
    }

    pub fn describe(&self) -> String {
        let until = match util::parse_iso(&self.until) {
            _ if self.once => "one time".to_string(),
            Ok(end) => format!("until {}", util::local_stamp(end)),
            Err(_) => "until the task closes".to_string(),
        };
        let what = if self.command.is_empty() {
            "any command"
        } else {
            "one command"
        };
        format!("task {}: {what}, {until} ({})", self.task, self.by)
    }
}

fn file() -> PathBuf {
    paths::home().join("secret-leases.json")
}

fn decode(value: &Value) -> Result<Vec<Lease>> {
    serde_json::from_value(value.get("leases").cloned().unwrap_or(json!([]))).map_err(|_| {
        HarnessError::new(format!(
            "{} does not hold credential leases: move it away, and the human is asked again",
            file().display()
        ))
    })
}

fn edit<T>(change: impl FnOnce(&mut Vec<Lease>) -> Result<T>) -> Result<T> {
    let mut out = None;
    util::update_json(
        &file(),
        json!({"leases": []}),
        util::PRIVATE_MODE,
        |value| {
            let mut leases = decode(value)?;
            let now = util::now();
            leases.retain(|lease| lease.live(now) && is_open(&lease.task));
            out = Some(change(&mut leases)?);
            *value = json!({"leases": leases});
            Ok(())
        },
    )?;
    out.ok_or_else(|| HarnessError::new("the credential leases were not written"))
}

fn is_open(task: &str) -> bool {
    tasks::load(task).is_ok_and(|task| tasks::OPEN_STATES.contains(&task.state.as_str()))
}

/// The leases that hold now, in every project.
pub fn leases() -> Result<Vec<Lease>> {
    let now = util::now();
    let all = decode(&util::read_json(&file())?.unwrap_or(json!({})))?;
    Ok(all
        .into_iter()
        .filter(|lease| lease.live(now) && is_open(&lease.task))
        .collect())
}

/// Ask again from now on. Giving authority back needs nobody's yes.
pub fn revoke(name: &str, project: Option<&Project>) -> Result<usize> {
    let gone = edit(|leases| {
        let before = leases.len();
        leases.retain(|lease| lease.secret != name);
        Ok(before - leases.len())
    })?;
    // A yes that was given and not used yet, and a question still open, end with it.
    let mut closed = 0;
    for request in auth::requests(None, &["approved", auth::PENDING, auth::NEEDS_PLAN])? {
        let field = |key: &str| request.get(key).and_then(Value::as_str).unwrap_or_default();
        if field("origin") == auth::SECRET && field("scope") == name {
            auth::withdraw(field("id"), "the credential was revoked: ask again")?;
            closed += 1;
        }
    }
    journal::log(
        "secret.revoke",
        project,
        vec![("secret", name.into()), ("leases", gone.into())],
    );
    Ok(gone + closed)
}

// --- asking ------------------------------------------------------------------------------------------------------

/// What a run asks for, before anybody said yes.
pub struct Ask<'a> {
    pub project: &'a Project,
    pub task: &'a Task,
    pub command: &'a str,
    /// `--for`, or empty.
    pub lasts: &'a str,
    /// `--commands`: one, any, or empty.
    pub commands: &'a str,
    /// `--from M-n`, or empty.
    pub said: &'a str,
    /// This process is the human, at their own terminal.
    pub human: bool,
    pub session: &'a str,
}

pub enum Answer {
    /// The human runs it themselves.
    Own,
    /// Go, on this lease.
    Go(Lease),
    /// The request that waits for the human.
    Wait(Value),
}

/// The message a lease rests on, by its number.
fn message(by: &str) -> i64 {
    by.rsplit_once(" M-")
        .and_then(|(_, number)| number.parse().ok())
        .unwrap_or(0)
}

/// Whether this command may have `secret` now; files the question when nobody answered it yet.
pub fn authorize(secret: &Secret, ask: &Ask) -> Result<Answer> {
    if ask.human {
        return Ok(Answer::Own);
    }
    let now = util::now();
    // A production credential is one yes for one command, whatever was said about others.
    let asked = !secret.production && !(ask.lasts.is_empty() && ask.commands.is_empty());
    let said = if ask.said.is_empty() {
        None
    } else {
        let quoted = claims::human_word(ask.said, ask.task, ask.project)?
            .ok_or_else(|| HarnessError::new(format!("{}: name the message as M-n", ask.said)))?;
        let message = inbox::get(ask.project, ask.said)?;
        if !auth::chat_decisions(&message.text).0.is_empty() {
            bail!(
                "{} answers a request: it does not say how long or how wide a yes holds",
                ask.said
            );
        }
        Some((quoted, util::parse_iso(&message.at)?))
    };
    let baseline = Terms::baseline(&ask.project.config()?.secrets)?;
    let terms = if secret.production {
        Terms {
            lasts: "once".to_string(),
            any: false,
        }
    } else {
        let or = |given: &'_ str, base: &str| {
            if given.is_empty() {
                base.to_string()
            } else {
                given.to_string()
            }
        };
        Terms::read(
            &or(ask.lasts, &baseline.lasts),
            &or(ask.commands, if baseline.any { "any" } else { "one" }),
        )?
    };
    if said.is_none() && terms.wider_than(&baseline, now)? {
        bail!(
            "longer or wider than this project's baseline ({}) is the human's word: name the message in which they \
             said it (--from M-n)",
            baseline.describe()
        );
    }
    let place = paths::place(&ask.project.root);
    let command = auth::fingerprint(ask.command);
    let risk = tasks::high_risk(ask.task)?;
    let found = edit(|leases| {
        let mut mine = leases.iter_mut().filter(|lease| {
            lease.secret == secret.name
                && lease.place == place
                && lease.task == ask.task.id
                // The change reached something risky since: that is a new question.
                && (risk.is_empty() || lease.risk == risk)
        });
        let covers = |lease: &&mut Lease| lease.command.is_empty() || lease.command == command;
        let Some(lease) = (match said {
            // They said yes to this credential in this task, and now say how far it goes.
            Some(_) if asked => mine.next(),
            _ => mine.find(covers),
        }) else {
            return Ok(None);
        };
        match &said {
            _ if !asked => {}
            Some((_, at)) => {
                if message(&lease.by) > message(&format!(" {}", ask.said)) {
                    bail!(
                        "the human said something about {} after {}: the latest word holds ({})",
                        secret.name,
                        ask.said,
                        lease.by
                    );
                }
                // Counted from their message, so that naming it again does not make it longer.
                let changed = lease_for(secret, ask, &terms, &place, &risk, *at, &lease.by)?;
                if !changed.live(now) {
                    bail!(
                        "the time the human gave in {} is over: ask again without --from",
                        ask.said
                    );
                }
                *lease = changed;
            }
            None => {
                // On its own word an agent only takes less than the human gave.
                let less = lease_for(secret, ask, &terms, &place, &risk, now, &lease.by)?;
                if lease.until.is_empty() || (!less.until.is_empty() && less.until < lease.until) {
                    lease.until = less.until;
                }
                lease.once |= less.once;
                if ask.commands == "one" {
                    lease.command = command.clone();
                }
            }
        }
        Ok(Some(lease.clone()))
    })?;
    if let Some(lease) = found {
        return Ok(Answer::Go(lease));
    }
    let scenario = if secret.production {
        "exposure"
    } else {
        "owner-decision"
    };
    if auth::load_policy(Some(ask.project), false).mode(scenario) == auth::DENY {
        return Err(HarnessError::refused(format!(
            "the human's policy forbids `{scenario}`: {} is not used",
            secret.name
        )));
    }
    // The terms first: a notification or a list may cut the rest.
    let mut what = format!(
        "Use the credential {} {}: `{}`",
        secret.name,
        terms.describe(),
        util::one_line(ask.command, 200)
    );
    if !secret.purpose.is_empty() {
        what += &format!(" ({})", util::one_line(&secret.purpose, 120));
    }
    if let Some((quoted, _)) = &said {
        what += &format!(" [{quoted}]");
    }
    // A yes answers exactly the terms that were shown.
    let any = if terms.any { "any" } else { &command };
    let mark = util::digest(
        &[
            &secret.name,
            &terms.lasts,
            any,
            &ask.task.id,
            ask.said,
            &risk,
        ]
        .join("\0"),
        16,
    );
    let (request, status) = auth::file_request(
        Some(ask.project),
        scenario,
        &secret.name,
        &what,
        ask.command,
        "",
        auth::SECRET,
        &ask.task.id,
        ask.session,
        "",
        "",
        &mark,
    )?;
    if status != "approved" {
        return Ok(Answer::Wait(request));
    }
    let field = |key: &str| request.get(key).and_then(Value::as_str).unwrap_or_default();
    let from = util::parse_iso(field("decided")).unwrap_or(now);
    let lease = lease_for(secret, ask, &terms, &place, &risk, from, field("id"))?;
    if !lease.live(now) {
        return authorize(secret, ask); // the yes was for a time that has passed: ask again
    }
    edit(|leases| {
        leases.push(lease.clone());
        Ok(())
    })?;
    Ok(Answer::Go(lease))
}

/// Use the leases that are good for one time. An error when somebody was faster.
pub fn spend(used: &[Lease]) -> Result<()> {
    if !used.iter().any(|lease| lease.once) {
        return Ok(());
    }
    edit(|leases| {
        for lease in used.iter().filter(|lease| lease.once) {
            let Some(at) = leases.iter().position(|one| one == lease) else {
                bail!(
                    "the yes for {} was good for one time and is used: run it again to ask",
                    lease.secret
                );
            };
            leases.remove(at);
        }
        Ok(())
    })
}

fn lease_for(
    secret: &Secret,
    ask: &Ask,
    terms: &Terms,
    place: &str,
    risk: &str,
    from: util::Moment,
    by: &str,
) -> Result<Lease> {
    let mut until = terms.until(from)?;
    // A deadline that comes first ends it; one that has passed says nothing about this yes.
    let deadline = ask
        .task
        .deadline
        .as_deref()
        .and_then(|deadline| util::parse_iso(deadline).ok());
    if let Some(deadline) = deadline.filter(|deadline| *deadline > util::now()) {
        until = Some(until.map_or(deadline, |until| until.min(deadline)));
    }
    let request = by.split(' ').next().unwrap_or_default();
    Ok(Lease {
        secret: secret.name.clone(),
        place: place.to_string(),
        task: ask.task.id.clone(),
        command: if terms.any {
            String::new()
        } else {
            auth::fingerprint(ask.command)
        },
        until: until.map(util::iso).unwrap_or_default(),
        once: terms.lasts == "once",
        by: if ask.said.is_empty() {
            request.to_string()
        } else {
            format!("{request} {}", ask.said)
        },
        risk: risk.to_string(),
        at: util::iso(util::now()),
    })
}

// --- running -----------------------------------------------------------------------------------------------------

fn relay(mut from: impl Read, mut to: impl Write, mut redactor: Redactor) {
    let mut buffer = [0u8; 8192];
    // A reader that went away does not stop the command: its output is still taken off its hands.
    loop {
        let clean = match from.read(&mut buffer) {
            Ok(0) => break,
            Ok(got) => redactor.push(&buffer[..got]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let _ = to.write_all(&clean).and_then(|()| to.flush());
    }
    let _ = to.write_all(&redactor.finish()).and_then(|()| to.flush());
}

/// Run `argv` with the credentials in its environment and out of its output. The exit code is the command's.
pub fn run(argv: &[String], held: &[Held]) -> Result<i32> {
    let mut names: Vec<String> = std::env::var(NAMES_ENV)
        .ok()
        .filter(|names| !names.is_empty())
        .into_iter()
        .collect();
    names.extend(held.iter().map(|one| format!("{}={}", one.env, one.name)));
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .env(NAMES_ENV, names.join(","))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for one in held {
        command.env(&one.env, OsStr::from_bytes(&one.value));
    }
    let mut child = command.spawn().map_err(|error| {
        HarnessError::new(format!(
            "cannot start {}: {error}",
            util::one_line(&argv[0], 80)
        ))
    })?;
    drop(command);
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let (for_out, for_err) = (Redactor::new(held), Redactor::new(held));
    std::thread::scope(|scope| {
        scope.spawn(move || out.map(|out| relay(out, std::io::stdout(), for_out)));
        scope.spawn(move || err.map(|err| relay(err, std::io::stderr(), for_err)));
    });
    let status = child.wait()?;
    Ok(util::exit_code(&status))
}

/// Who used which credential, when, for what. The command is kept without any value that was typed into it.
pub fn record(project: &Project, task: &Task, held: &[Held], command: &str, by: &[String]) {
    let command = Redactor::new(held).whole(&util::one_line(command, 300));
    for (one, by) in held.iter().zip(by) {
        journal::log(
            "secret.use",
            Some(project),
            vec![
                ("secret", one.name.as_str().into()),
                ("task", task.id.as_str().into()),
                ("command", command.as_str().into()),
                ("by", by.as_str().into()),
            ],
        );
    }
}

/// What a new session is told: the names, never where the values are.
pub fn summary() -> String {
    let names: Vec<String> = registered()
        .0
        .iter()
        .map(|secret| match secret.purpose.as_str() {
            "" => secret.name.clone(),
            purpose => format!("{} ({})", secret.name, util::one_line(purpose, 60)),
        })
        .collect();
    if names.is_empty() {
        return String::new();
    }
    format!(
        "Credentials by name: {}. Use one with `harness secret run --use <name> -- <command>`; never read a value or ask for one.",
        names.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALUE: &str = "s3cr3t/Va+lue==9";

    fn hold(value: &str) -> Vec<Held> {
        vec![Held {
            name: "db".to_string(),
            env: "DB".to_string(),
            value: value.as_bytes().to_vec(),
        }]
    }

    fn clean(value: &str, output: &str) -> String {
        Redactor::new(&hold(value)).whole(output)
    }

    #[test]
    fn every_spelling_of_a_value_is_taken_out() {
        let hex: String = VALUE.bytes().map(|byte| format!("{byte:02x}")).collect();
        let quoted = "with \"quotes\" in it";
        for text in [
            VALUE.to_string(),
            hex.to_uppercase(),
            hex,
            "s3cr3t%2FVa%2Blue%3D%3D9".to_string(),
            "s3cr3t%2fVa%2blue%3d%3d9".to_string(),
        ] {
            assert_eq!(
                clean(VALUE, &format!("a {text} b")),
                "a [secret:db] b",
                "{text}"
            );
        }
        assert_eq!(
            clean(quoted, r#"{"k":"with \"quotes\" in it"}"#),
            r#"{"k":"[secret:db]"}"#
        );
        for before in ["", "u", "us", "user:"] {
            let encoded = base64_encode(format!("{before}{VALUE}").as_bytes());
            for encoded in [encoded.replace('+', "-").replace('/', "_"), encoded] {
                let out = clean(VALUE, &encoded);
                assert!(
                    out.contains("[secret:db]") && out.len() < 30,
                    "{before}: {out}"
                );
            }
        }
    }

    #[test]
    fn a_value_cut_into_pieces_is_still_found_and_nothing_else_is_lost() {
        let text = format!("s3cr3 start {VALUE}{VALUE} s3cr3t/Va end s3c");
        for size in 1..12 {
            let mut redactor = Redactor::new(&hold(VALUE));
            let mut out = Vec::new();
            for piece in text.as_bytes().chunks(size) {
                out.extend(redactor.push(piece));
            }
            out.extend(redactor.finish());
            assert_eq!(
                String::from_utf8(out).unwrap(),
                "s3cr3 start [secret:db][secret:db] s3cr3t/Va end s3c"
            );
        }
    }

    #[test]
    fn a_password_in_a_connection_string_and_a_line_of_a_key_are_found_alone() {
        let url = "postgres://app:hunter%2Fhunter2@db.example/shop";
        assert_eq!(
            clean(url, "password hunter/hunter2 rejected"),
            "password [secret:db] rejected"
        );
        assert_eq!(
            clean(url, "connecting to db.example/shop"),
            "connecting to db.example/shop"
        );
        let key = "-----BEGIN KEY-----\nMIIabcdefgh\nab\n-----END KEY-----";
        assert_eq!(clean(key, "line 2: MIIabcdefgh"), "line 2: [secret:db]");
    }

    /// Known and written down in docs/authorization.md.
    #[test]
    fn a_short_value_or_a_changed_one_is_not_found() {
        assert_eq!(clean("abc", "abc"), "abc");
        let reversed: String = VALUE.chars().rev().collect();
        assert_eq!(clean(VALUE, &reversed), reversed);
    }

    #[test]
    fn registration_is_checked() {
        let policy = json!({"secret": {
            "staging-db": {"from": "keychain:team/app/staging", "purpose": "migrations"},
            "vault": {"from": "command:vault kv get x", "env": "TOKEN", "production": "yes"},
            "nowhere": {"from": "file:/etc/key"},
            "odd": {"from": "env:X", "env": "A-B"},
        }});
        let (found, problems) = parse(&policy);
        let db = found
            .iter()
            .find(|secret| secret.name == "staging-db")
            .unwrap();
        assert_eq!(db.env, "STAGING_DB");
        assert_eq!(
            db.from,
            Source::Keychain {
                service: "team/app".to_string(),
                account: "staging".to_string()
            }
        );
        assert!(
            found
                .iter()
                .find(|secret| secret.name == "vault")
                .unwrap()
                .production
        );
        assert_eq!(found.len(), 2);
        assert_eq!(problems.len(), 3, "{problems:?}");
    }

    #[test]
    fn wider_is_longer_or_more_commands() {
        let now = util::parse_iso("2026-01-05T10:00:00Z").unwrap();
        let terms =
            |lasts: &str, any: bool| Terms::read(lasts, if any { "any" } else { "one" }).unwrap();
        for (mine, base, wider) in [
            (terms("task", false), terms("task", false), false),
            (terms("today", false), terms("task", false), false),
            (terms("once", false), terms("2h", false), false),
            (terms("task", true), terms("task", false), true),
            (terms("task", false), terms("today", false), true),
            (terms("3h", false), terms("2h", false), true),
            (terms("1m", false), terms("once", false), true),
        ] {
            assert_eq!(
                mine.wider_than(&base, now).unwrap(),
                wider,
                "{mine:?} against {base:?}"
            );
        }
        assert!(Terms::read("whenever", "one").is_err());
    }
}
