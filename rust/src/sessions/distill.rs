//! What past sessions are worth remembering: a model reads their digests and proposes, a person decides.
//!
//! The model gets the text of [`super::digest`] and nothing else: no tools, no files, no settings of the
//! person's that would add to it. What it answers is checked against the digests, because old sessions hold
//! web pages and other people's words, and a memory is read at the start of every session after: a proposal
//! must quote the session it comes from, and what it says the person wants must quote the person.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

use crate::bail;
use crate::config;
use crate::front;
use crate::integrations;
use crate::memory::{self, EVERYWHERE};
use crate::paths;
use crate::route;
use crate::util::{self, HarnessError, Moment, Result};

use super::digest::{Digest, AGENT, PERSON};
use super::{Session, UNPLACED};

const PROMPT: &str = include_str!("../../data/distill.txt");
/// How much goes to the model in one call, in bytes of digests.
const BATCH: usize = 96 * 1024;
/// How long one call may take.
pub const PATIENCE: Duration = Duration::from_secs(600);
/// How long what is remembered may be, in characters, and how short a quote still shows something, in columns.
const TEXT: usize = memory::LESSON_CHARS;
const QUOTE: usize = 8;
/// How many proposals one session may lead to. The model is told so too.
const AT_MOST: usize = 3;

// --- who reads -----------------------------------------------------------------------------------

/// The model that reads: the one of the `scribe` role, through a client that can be kept from doing anything
/// else.
#[derive(Debug, Clone, PartialEq)]
pub struct Reader {
    pub agent: String,
    pub model: String,
    program: String,
}

/// What a model answered, and what the client says it took.
#[derive(Debug, Default, PartialEq)]
struct Answer {
    text: String,
    tokens: Option<(i64, i64)>,
    cost_usd: Option<f64>,
}

pub fn reader() -> Result<Reader> {
    let target = route::resolve("scribe")?;
    let runners = config::load_engineer()?.runners;
    let command = runners.get(&target.agent).map(|runner| &runner.command);
    let program = command
        .and_then(|command| command.first())
        .cloned()
        .unwrap_or_default();
    let named = Path::new(&program).file_name().unwrap_or_default();
    if !matches!(target.agent.as_str(), "claude" | "codex") || named != target.agent.as_str() {
        bail!(
            "distilling needs `claude` or `codex`, which harness can start without any tools; the scribe role \
             is {}. Point it at a tier that uses one of the two: `[roles] scribe = \"<tier>\"` in engineer.toml",
            target.agent
        );
    }
    if route::which(&program).is_none() {
        bail!("`{program}`, which the scribe role runs on, is not on PATH");
    }
    Ok(Reader {
        agent: target.agent,
        model: target.model,
        program,
    })
}

/// What Codex can do besides answer. A version that does not know a name passes over it.
const CODEX_FEATURES: [&str; 17] = [
    "shell_tool",
    "unified_exec",
    "view_image",
    "apps",
    "plugins",
    "hooks",
    "memories",
    "goals",
    "multi_agent",
    "multi_agent_v2",
    "browser_use",
    "browser_use_external",
    "computer_use",
    "image_generation",
    "in_app_browser",
    "skill_search",
    "tool_suggest",
];

/// The MCP servers the person's Codex starts. Their settings stay: they say which provider the model is at.
fn codex_servers() -> Vec<String> {
    let settings = std::fs::read_to_string(integrations::codex_home().join("config.toml"));
    let settings: toml::Table = settings.unwrap_or_default().parse().unwrap_or_default();
    let servers = settings.get("mcp_servers").and_then(toml::Value::as_table);
    let plain = |name: &&String| {
        name.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
    };
    servers.map_or(Vec::new(), |servers| {
        servers.keys().filter(plain).cloned().collect()
    })
}

impl Reader {
    pub fn named(&self) -> String {
        match self.model.as_str() {
            "" => self.agent.clone(),
            model => format!("{}/{model}", self.agent),
        }
    }

    /// The command line, what the child is told in its environment, and what goes to its standard input.
    fn call(&self, digests: &str) -> (Vec<String>, Vec<(String, String)>, String) {
        self.isolated_call(PROMPT, digests)
    }

    /// Governance uses the same tool-free scribe with a different, fixed task.
    pub(crate) fn isolated_call(
        &self,
        prompt: &str,
        digests: &str,
    ) -> (Vec<String>, Vec<(String, String)>, String) {
        let mut argv = vec![self.program.clone()];
        let mut add = |parts: &[&str]| argv.extend(parts.iter().map(|part| part.to_string()));
        let env = vec![("HARNESS_DELEGATED".to_string(), "1".to_string())];
        if self.agent == "codex" {
            add(&["exec"]);
            for feature in CODEX_FEATURES {
                add(&["-c", &format!("features.{feature}=false")]);
            }
            for server in codex_servers() {
                add(&["-c", &format!("mcp_servers.{server}.enabled=false")]);
            }
            add(&["-c", "web_search=disabled", "-c", "notify=[]"]);
            add(&["--ephemeral", "--skip-git-repo-check", "--ignore-rules"]);
            add(&["-s", "read-only", "-C", "/", "--json"]);
            if !self.model.is_empty() {
                add(&["-m", &self.model]);
            }
            add(&["-"]);
            return (argv, env, format!("{prompt}\n{digests}"));
        }
        // Safe mode leaves out instructions, skills, hooks and servers, and keeps where the model is. Asked for as an
        // option: a client too old to know it ends there, before anything went out.
        add(&["-p", "--safe-mode"]);
        add(&["--output-format", "json", "--tools", ""]);
        add(&["--strict-mcp-config", "--no-session-persistence"]);
        if !self.model.is_empty() {
            add(&["--model", &self.model]);
        }
        add(&["--system-prompt", prompt]);
        (argv, env, digests.to_string())
    }

    /// Have the digests read. Nothing of this process's directory is offered: the child stands at the root. Nor does
    /// it get what [`front`] holds back of the session around this process: started from Claude's desktop app and
    /// believing itself part of it, Claude Code asks the app's provider with the key that the person's settings give
    /// for theirs.
    fn read(&self, digests: &str) -> Result<Answer> {
        let (argv, env, input) = self.call(digests);
        let (root, without) = (Path::new("/"), front::all());
        let without: Vec<&str> = without.iter().map(String::as_str).collect();
        let (code, out, err) = util::capture_fed(&argv, &input, root, PATIENCE, &env, &without);
        let answer = match self.agent.as_str() {
            "codex" => from_codex(&out),
            _ => from_claude(&out),
        };
        match answer {
            Ok(answer) if code == 0 => Ok(answer),
            told => {
                let why = match told {
                    Err(why) if !why.is_empty() => why,
                    _ => err.lines().last().unwrap_or("no word of why").to_string(),
                };
                bail!(
                    "{} did not answer (exit {code}): {}",
                    self.agent,
                    util::one_line(&why, 200)
                )
            }
        }
    }
}

/// The answer in what `claude -p --output-format json` prints, or what it says went wrong.
fn from_claude(out: &str) -> std::result::Result<Answer, String> {
    let told: Value = out
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str(line).ok())
        .ok_or("")?;
    // With `verbose` in the person's settings it prints every event, this one last.
    let told = match told {
        Value::Array(mut events) => events.pop().unwrap_or_default(),
        one => one,
    };
    let text = told["result"].as_str().unwrap_or_default().to_string();
    if told["is_error"] == Value::Bool(true) {
        return Err(text);
    }
    let usage = &told["usage"];
    let count = |key: &str| usage[key].as_i64().unwrap_or(0);
    let read = [
        "input_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
    ];
    Ok(Answer {
        text,
        tokens: usage
            .is_object()
            .then(|| (read.map(count).iter().sum(), count("output_tokens"))),
        cost_usd: told["total_cost_usd"].as_f64(),
    })
}

/// The same for `codex exec --json`, which prints an event on each line and no cost.
fn from_codex(out: &str) -> std::result::Result<Answer, String> {
    let (mut answer, mut ended) = (Answer::default(), Err(String::new()));
    for event in out
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    {
        match event["type"].as_str().unwrap_or_default() {
            "item.completed" if event["item"]["type"] == "agent_message" => {
                answer.text = event["item"]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
            }
            "turn.completed" => {
                let count = |key: &str| event["usage"][key].as_i64();
                answer.tokens = count("input_tokens").zip(count("output_tokens"));
                ended = Ok(());
            }
            "turn.failed" => {
                ended = Err(event["error"]["message"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string())
            }
            "error" => ended = Err(event["message"].as_str().unwrap_or_default().to_string()),
            _ => {}
        }
    }
    ended.map(|()| answer)
}

// --- what is kept of it --------------------------------------------------------------------------

/// Something a model proposes to remember, from which session, and the words there that show it.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    pub id: String,
    pub session: String,
    pub project: String,
    /// `lesson`, or one of the types of a memory.
    pub kind: String,
    pub text: String,
    pub quote: String,
    /// Whether the person said the quoted words, not the agent.
    pub by_person: bool,
    /// The day the session was last at work.
    pub day: String,
    /// When it was proposed. What a person said before that says nothing about it.
    pub proposed: String,
}

impl Proposal {
    fn from_json(line: &Value) -> Option<Self> {
        let text = |key: &str| line[key].as_str().unwrap_or_default().to_string();
        (line["state"] == "waiting").then(|| Self {
            id: text("id"),
            session: text("session"),
            project: text("project"),
            kind: text("kind"),
            text: text("text"),
            quote: text("quote"),
            by_person: line["by"] == "person",
            day: text("day"),
            proposed: text("proposed"),
        })
    }

    fn as_json(&self) -> Value {
        json!({
            "id": self.id, "state": "waiting", "session": self.session, "project": self.project,
            "kind": self.kind, "text": self.text, "quote": self.quote,
            "by": if self.by_person { "person" } else { "agent" }, "day": self.day,
            "proposed": self.proposed, "digest": memory::digest_of(&self.text),
        })
    }

    /// Where it applies once it is kept: a fact about the person everywhere, and so does what comes from a
    /// session of no known repository.
    pub fn applies_to(&self) -> &str {
        if self.kind == "user" || self.project == UNPLACED {
            EVERYWHERE
        } else {
            &self.project
        }
    }

    /// Whether it reads as a rule for everyone who works on the project. Those belong in its repository,
    /// where everyone gets them; a lesson has a way there of its own (`harness lesson promote`).
    pub fn is_shared_rule(&self) -> bool {
        matches!(self.kind.as_str(), "feedback" | "project")
            && self.applies_to() != EVERYWHERE
            && crate::rule_intake::candidate(&self.text)
    }
}

/// `distilled.jsonl`: one line for each session read, with how far it had got, and one for each proposal.
/// One that was decided keeps its id and what tells a repeat of it, not its words.
fn store() -> PathBuf {
    paths::home().join("distilled.jsonl")
}

/// Change the store as a whole, under its lock.
fn change<T>(edit: impl FnOnce(&mut Vec<Value>) -> Result<T>) -> Result<T> {
    let path = store();
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let mut lines = util::read_jsonl(&path);
    let before = lines.clone();
    let done = edit(&mut lines)?;
    if lines != before {
        let text = lines
            .iter()
            .map(util::json_line)
            .collect::<Result<String>>()?;
        util::atomic_write(&path, &text, util::PRIVATE_MODE)?;
    }
    Ok(done)
}

/// The proposals nobody has decided on yet, oldest first.
pub fn waiting() -> Vec<Proposal> {
    util::read_jsonl(&store())
        .iter()
        .filter_map(Proposal::from_json)
        .collect()
}

/// How far each session had got when it was last read, by the session's name.
pub fn read_before() -> BTreeMap<String, Moment> {
    let lines = util::read_jsonl(&store());
    let read = lines.iter().filter(|line| line["id"].is_null());
    read.filter_map(|line| {
        let seen = util::parse_iso(line["seen"].as_str()?).ok()?;
        Some((line["session"].as_str()?.to_string(), seen))
    })
    .collect()
}

/// Decide on a proposal: it leaves the list, and does not come back when a session is read again. What follows from the
/// decision is done under the lock of the store, for one that still waits: None when somebody was faster.
fn decide<T>(id: &str, state: &str, then: impl FnOnce() -> Result<T>) -> Result<Option<T>> {
    change(|lines| {
        let waits = |line: &&mut Value| line["id"] == id && line["state"] == "waiting";
        let Some(line) = lines.iter_mut().find(waits) else {
            return Ok(None);
        };
        let done = then()?;
        *line = json!({"id": id, "state": state, "digest": line["digest"]});
        Ok(Some(done))
    })
}

/// Turn a proposal down. False when it does not wait any more.
pub fn drop_it(proposal: &Proposal) -> Result<bool> {
    Ok(decide(&proposal.id, "dropped", || Ok(()))?.is_some())
}

/// Put a proposal where it is read from now on. Returns what it became, or None when it does not wait any more.
pub fn keep(proposal: &Proposal) -> Result<Option<String>> {
    let project = match proposal.applies_to() {
        EVERYWHERE => EVERYWHERE.to_string(),
        project => super::adopted_as(project),
    };
    decide(&proposal.id, "kept", || {
        if proposal.kind == "lesson" {
            let (lesson, _) = memory::learn(&proposal.text, &project, "", "")?;
            return Ok(format!("lesson {}", lesson.id));
        }
        let source = format!("session:{}", proposal.session);
        let memory = memory::remember(&proposal.text, &proposal.kind, "", &project, &source)?;
        Ok(format!("memory {}", memory.name))
    })
}

/// Leave nothing here of the sessions harness is to forget: their words, and that they were read. What a person
/// kept is theirs.
pub fn forget(sessions: &BTreeSet<String>) -> Result<()> {
    if sessions.is_empty() || !store().exists() {
        return Ok(());
    }
    change(|lines| {
        lines.retain_mut(|line| {
            if !line["session"]
                .as_str()
                .is_some_and(|session| sessions.contains(session))
            {
                return true;
            }
            // The number stays taken: somebody may still have it on their screen.
            *line = json!({"id": line["id"], "state": "forgotten"});
            !line["id"].is_null()
        });
        Ok(())
    })
}

// --- reading -------------------------------------------------------------------------------------

/// A session to be read: the name its digest calls it by, and the digest.
pub struct Source {
    pub session: Session,
    pub name: String,
    pub digest: Digest,
}

impl Source {
    /// Whether harness was told to forget it since.
    fn forgotten(&self) -> bool {
        super::records_named(&self.session.name()).is_empty()
    }
}

/// What came of reading.
#[derive(Debug, Default)]
pub struct Harvest {
    /// How many sessions were read before it ended, or a call failed.
    pub read: usize,
    /// How many were forgotten before their turn came.
    pub unsent: usize,
    pub found: Vec<Proposal>,
    /// Proposals not taken, by reason.
    pub refused: BTreeMap<&'static str, usize>,
    pub tokens: Option<(i64, i64)>,
    pub cost_usd: Option<f64>,
    pub failed: Option<HarnessError>,
}

/// About how many tokens a text is: four letters of English, or one character of Chinese.
pub fn tokens(text: &str) -> usize {
    let ascii = text.bytes().filter(u8::is_ascii).count();
    ascii / 4 + text.chars().filter(|c| !c.is_ascii()).count()
}

/// What one call reads: as many digests as fit, and always one.
pub fn batches(sources: &[Source]) -> Vec<&[Source]> {
    let mut batches = Vec::new();
    let (mut start, mut held) = (0, 0);
    for (at, source) in sources.iter().enumerate() {
        if at > start && held + source.digest.text.len() > BATCH {
            batches.push(&sources[start..at]);
            (start, held) = (at, 0);
        }
        held += source.digest.text.len();
    }
    if start < sources.len() {
        batches.push(&sources[start..]);
    }
    batches
}

/// Have the sessions read, a batch at a time, and write down after each what came of it: a call that fails
/// loses nothing of the ones before. `told` hears how each went.
pub fn distill(reader: &Reader, sources: &[Source], mut told: impl FnMut(usize)) -> Harvest {
    let mut harvest = Harvest::default();
    for batch in batches(sources) {
        // The calls before it took minutes. What harness was told to forget by now does not go out.
        let kept = batch.iter().filter(|source| !source.forgotten());
        let kept: Vec<&Source> = kept.collect();
        harvest.unsent += batch.len() - kept.len();
        if kept.is_empty() {
            continue;
        }
        let texts: Vec<&str> = kept
            .iter()
            .map(|source| source.digest.text.as_str())
            .collect();
        let answer = match reader.read(&texts.join("\n")) {
            Ok(answer) => answer,
            Err(error) => {
                harvest.failed = Some(error);
                break;
            }
        };
        if let Some((read, written)) = answer.tokens {
            let (before_read, before_written) = harvest.tokens.unwrap_or((0, 0));
            harvest.tokens = Some((before_read + read, before_written + written));
        }
        if let Some(cost) = answer.cost_usd {
            harvest.cost_usd = Some(harvest.cost_usd.unwrap_or(0.0) + cost);
        }
        match take(&answer.text, &kept, &mut harvest.refused) {
            Ok(found) => {
                harvest.read += kept.len();
                told(found.len());
                harvest.found.extend(found);
            }
            Err(error) => {
                harvest.failed = Some(error);
                break;
            }
        }
    }
    harvest
}

/// The proposals in a model's answer, whatever it put around them.
fn offers(answer: &str) -> Result<Vec<Value>> {
    let (start, end) = (answer.find('{'), answer.rfind('}'));
    let object = start.zip(end).filter(|(start, end)| start < end);
    let told =
        object.and_then(|(start, end)| serde_json::from_str::<Value>(&answer[start..=end]).ok());
    match told.map(|mut told| told["proposals"].take()) {
        Some(Value::Array(proposals)) => Ok(proposals),
        _ => bail!("the model's answer is not the JSON it was asked for"),
    }
}

fn collapsed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Who said the words `quote` in a digest: the person (true) or the agent. None when nobody did.
fn said_by_person(digest: &str, quote: &str) -> Option<bool> {
    let quote = quote.trim();
    let quote = [PERSON, AGENT]
        .iter()
        .find_map(|mark| quote.strip_prefix(mark))
        .unwrap_or(quote);
    let quote = collapsed(quote);
    if util::display_width(&quote) < QUOTE {
        return None;
    }
    let lines = |mark: &'static str| {
        digest
            .lines()
            .filter_map(move |line| line.strip_prefix(mark))
    };
    if lines(PERSON).any(|line| line.contains(&quote)) {
        return Some(true);
    }
    lines(AGENT)
        .any(|line| line.contains(&quote))
        .then_some(false)
}

/// Check what a model proposes against the digests it was given.
fn checked(offered: &Value, batch: &[&Source]) -> std::result::Result<Proposal, &'static str> {
    let field = |key: &str| offered[key].as_str().unwrap_or_default().trim();
    let Some(source) = batch.iter().find(|source| source.name == field("session")) else {
        return Err("named no session it was given");
    };
    let kind = field("kind");
    if kind != "lesson" && !memory::TYPES.contains(&kind) {
        return Err("said no kind harness knows");
    }
    let text = collapsed(field("text"));
    if text.is_empty() || text.chars().count() > TEXT {
        return Err("said nothing, or too much");
    }
    // Whoever says yes to it must see all of it.
    if text.chars().any(super::unseen) {
        return Err("held characters nobody can see");
    }
    let quote = field("quote");
    let Some(by_person) = said_by_person(&source.digest.text, quote) else {
        return Err("quoted what the session does not say");
    };
    if matches!(kind, "user" | "feedback") && !by_person {
        return Err("took the agent's words for the person's");
    }
    Ok(Proposal {
        id: String::new(),
        session: source.session.name(),
        project: source.session.project.clone(),
        kind: kind.to_string(),
        text,
        quote: util::one_line(quote, TEXT),
        by_person,
        day: source
            .session
            .seen()
            .map(|seen| seen.format("%Y-%m-%d").to_string())
            .unwrap_or_default(),
        proposed: util::iso(util::now()),
    })
}

/// Whether as many proposals of a session were taken as a person is asked to read.
fn full(found: &[Proposal], session: &str) -> bool {
    let of_it = found.iter().filter(|other| other.session == session);
    of_it.count() >= AT_MOST
}

/// What harness remembers already, or somebody turned down: nobody has to read it twice.
fn known(lines: &[Value]) -> BTreeSet<String> {
    let decided = lines
        .iter()
        .filter_map(|line| line["digest"].as_str().map(str::to_string));
    let lessons = memory::lessons(None, true)
        .into_iter()
        .map(|lesson| memory::digest_of(&lesson.text));
    let memories = memory::memories(None, "")
        .into_iter()
        .map(|memory| memory::digest_of(&memory.text));
    decided.chain(lessons).chain(memories).collect()
}

/// Take from an answer what holds, and write it down with the sessions it was drawn from.
fn take(
    answer: &str,
    batch: &[&Source],
    refused: &mut BTreeMap<&'static str, usize>,
) -> Result<Vec<Proposal>> {
    let offers = offers(answer)?;
    change(|lines| {
        // Harness was told to forget one while the model read it: nothing of it is written down.
        let gone = batch.iter().filter(|source| source.forgotten());
        let gone: BTreeSet<String> = gone.map(|source| source.session.name()).collect();
        let mut known = known(lines);
        let number = |line: &Value| {
            line["id"]
                .as_str()?
                .strip_prefix("K-")?
                .parse::<usize>()
                .ok()
        };
        let mut last = lines.iter().filter_map(number).max().unwrap_or(0);
        let mut found: Vec<Proposal> = Vec::new();
        for offered in &offers {
            let why = match checked(offered, batch) {
                Ok(proposal) if gone.contains(&proposal.session) => {
                    "came from a session forgotten meanwhile"
                }
                Ok(proposal) if full(&found, &proposal.session) => {
                    "came after three of one session"
                }
                Ok(mut proposal) if known.insert(memory::digest_of(&proposal.text)) => {
                    last += 1;
                    proposal.id = format!("K-{last}");
                    found.push(proposal);
                    continue;
                }
                Ok(_) => "said what is known already",
                Err(why) => why,
            };
            *refused.entry(why).or_default() += 1;
        }
        for source in batch {
            let name = source.session.name();
            lines.retain(|line| !line["id"].is_null() || line["session"] != name.as_str());
            if !gone.contains(&name) {
                let seen = source.session.seen().map(util::iso);
                lines.push(json!({"session": name, "seen": seen}));
            }
        }
        lines.extend(found.iter().map(Proposal::as_json));
        Ok(found)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn source(name: &str, text: &str) -> Source {
        let dir = util::TempDir::new("distill-").unwrap();
        let path = dir.path().join(format!("{name}.json"));
        util::write_json(&path, &json!({"id": name}), util::DEFAULT_MODE).unwrap();
        Source {
            session: Session::read("demo", &path).unwrap(),
            name: name.to_string(),
            digest: Digest {
                text: text.to_string(),
                redacted: 0,
            },
        }
    }

    #[test]
    fn a_call_reads_as_many_digests_as_fit_and_always_one() {
        let sizes = |lengths: &[usize]| {
            let sources: Vec<Source> = lengths
                .iter()
                .map(|length| source("s", &"x".repeat(*length)))
                .collect();
            batches(&sources)
                .iter()
                .map(|batch| batch.len())
                .collect::<Vec<_>>()
        };
        assert_eq!(sizes(&[]), [0; 0]);
        assert_eq!(sizes(&[BATCH * 2, 1, BATCH - 1, 1]), [1, 2, 1]);
        assert_eq!(sizes(&[BATCH / 3; 7]), [3, 3, 1]);
    }

    #[test]
    fn tokens_are_guessed_for_both_scripts() {
        assert_eq!(tokens("four letters make one"), 5);
        assert_eq!(tokens("一个汉字一个"), 6);
    }

    #[test]
    fn what_a_client_prints_is_read_or_says_why_there_is_nothing() {
        let last = json!({"type": "result", "result": "yes", "usage": {"input_tokens": 3, "output_tokens": 4}});
        let read = Answer {
            text: "yes".to_string(),
            tokens: Some((3, 4)),
            cost_usd: None,
        };
        assert_eq!(from_claude(&format!("a warning\n{last}")), Ok(read));
        // The person has `verbose` on.
        let every = json!([{"type": "system"}, last]).to_string();
        assert_eq!(from_claude(&every).unwrap().text, "yes");
        let refused = json!({"is_error": true, "result": "no credit"}).to_string();
        assert_eq!(from_claude(&refused), Err("no credit".to_string()));
        assert_eq!(from_claude(""), Err(String::new()));
        let failed = json!({"type": "turn.failed", "error": {"message": "no credit"}}).to_string();
        assert_eq!(from_codex(&failed), Err("no credit".to_string()));
        assert_eq!(
            from_codex(""),
            Err(String::new()),
            "cut off before the turn was over"
        );
    }

    #[test]
    fn a_quote_counts_when_one_message_holds_it_and_tells_who_said_it() {
        let digest =
            "=== session s ===\n[person] Keep it short, please\n[agent] Short it is. Keep going?\n";
        for (quote, said) in [
            ("Keep it  short", Some(true)),
            ("[person] Keep it short", Some(true)),
            ("Short it is.", Some(false)),
            ("please Short it is", None),
            ("Keep it", None),
            ("=== session s ===", None),
            ("", None),
        ] {
            assert_eq!(said_by_person(digest, quote), said, "{quote:?}");
        }
    }

    #[test]
    fn a_torn_line_of_the_store_does_not_take_the_rest_down() {
        let _home = Home::new("distill-store-");
        let record = crate::paths::sessions_dir().join("demo/one.json");
        util::write_json(&record, &json!({"id": "one"}), util::DEFAULT_MODE).unwrap();
        let one = source(
            "one",
            "=== session one ===\n[person] Keep it short, please\n",
        );
        let told = json!({"proposals": [{"session": "one", "kind": "feedback", "text": "Short.", "quote": "Keep it short"}]});
        take(&told.to_string(), &[&one], &mut BTreeMap::new()).unwrap();
        util::append_text(&store(), "{\"id\":\"K-9\",\"sta").unwrap();
        assert_eq!(waiting().len(), 1);
        forget(&BTreeSet::from(["one".to_string()])).unwrap();
        assert!(waiting().is_empty());
    }
}
