//! What engineers on different machines know, passed on through a git repository the human owns.
//!
//! Every engineer who joins writes one directory of it, their own: `given.json` holds what they pass on and to
//! whom, `held.json` what they took in from others and what came of it. So two machines never write the same
//! file, an update or a withdrawal reaches a machine at its next sync, and nothing runs in between.
//!
//! What another machine wrote is data: names are made safe, lengths are bounded, and it is kept as somebody
//! else's. A skill acts by itself, so a sync only says that it is there ([`crate::skills`]). Whoever can push to the repository can put text in front of these agents; joining accepts that.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;

use crate::bail;
use crate::journal;
use crate::memory::{self, MemoryMeta, Origin, EVERYWHERE};
use crate::methods::{self, Page};
use crate::paths;
use crate::share;
use crate::skills::{self, Files, Installed};
use crate::tasks;
use crate::util::{self, HarnessError, Result};
use crate::worker;

/// Where the engineer is joined to, and what they give and took. The human's to change, like the policy.
const STATE: &str = "exchange.json";
const CHECKOUT: &str = "exchange";
const BRANCH: &str = "main";
const SCHEMA: &str = "harness.exchange/v1";
const LIMIT: Duration = Duration::from_secs(120);
/// How often a push is tried again after another machine was first.
const TRIES: usize = 5;
/// How long the checkout is waited for. A sync calls git a dozen times, and others may be in line already.
const PATIENCE: Duration = Duration::from_secs(600);
// One call that hangs is given up by whoever made it, before anybody gives up on them.
const _: () = assert!(PATIENCE.as_secs() > LIMIT.as_secs());
/// The longest text taken in from another machine: a playbook's.
const LONGEST: usize = methods::LONGEST;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Lesson,
    Memory,
    Playbook,
    Skill,
    /// What a newer harness passes on and this one does not know: it is left out, and the rest is read.
    #[serde(other)]
    Unknown,
}

/// One thing passed on, as it was when the human said yes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Given {
    pub kind: Kind,
    /// What the engineer who gives it calls it: `L-3`, or a name.
    pub name: String,
    /// Engineers' ids, or `all`.
    pub to: BTreeSet<String>,
    pub text: String,
    /// The project it applies in, or `*`.
    pub project: String,
    /// A memory's type; a playbook's title and the work it is for.
    pub sort: String,
    pub title: String,
    pub when: String,
    /// The run that showed it works, the task it was used on, or where the fact is from.
    pub proof: String,
    /// What a skill holds.
    #[serde(skip_serializing_if = "Files::is_empty")]
    pub files: Files,
    /// The human's message that said so, on that machine.
    pub by: String,
}

impl Given {
    /// Changes when the content does, not when it goes to somebody else as well.
    pub(crate) fn rev(&self) -> String {
        if self.kind == Kind::Skill {
            return util::digest(&serde_json::to_string(&self.files).unwrap_or_default(), 16);
        }
        util::digest(
            &[
                &self.text,
                &self.project,
                &self.sort,
                &self.title,
                &self.when,
            ]
            .map(|part| part.as_str())
            .join("\u{0}"),
            16,
        )
    }

    fn is_for(&self, id: &str) -> bool {
        self.to.contains(id) || self.to.contains("all")
    }

    /// Whether it may be kept here at all: another machine wrote it.
    fn sound(&self) -> bool {
        let line =
            |part: &&String| part.chars().count() <= 400 && !part.chars().any(char::is_control);
        let fits = [
            &self.name,
            &self.project,
            &self.title,
            &self.when,
            &self.proof,
            &self.by,
        ]
        .iter()
        .all(line)
            && self.name.chars().count() <= 100;
        let sort = self.kind != Kind::Memory
            || (self.sort != "user" && memory::TYPES.contains(&self.sort.as_str()));
        let known = self.kind != Kind::Unknown
            && (self.kind != Kind::Skill
                || (skills::wrong(&self.files).is_none()
                    && self.name == util::slugify(&self.name, 60)));
        fits && sort
            && known
            && !self.name.is_empty()
            && !self.text.trim().is_empty()
            && self.text.chars().count() <= LONGEST
    }
}

/// One thing taken in, and what came of it here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Held {
    from: String,
    kind: Kind,
    name: String,
    /// What it is called here, since when, and which content.
    called: String,
    since: String,
    rev: String,
    /// Removed or rewritten here: it is not put back.
    gone: bool,
    /// Known here before it was given: this engineer's own, under `called`.
    own: bool,
    again: i64,
    check: bool,
    closed: usize,
    opened: usize,
    /// Where a skill was written. It stays on this machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    installed: Option<Installed>,
}

/// The human's word that a release did well here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Vouch {
    version: String,
    at: String,
    by: String,
    /// How many tasks were closed with it by then.
    closed: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    repository: String,
    /// What this engineer is called there.
    id: String,
    /// Shows that a directory in the repository is this home's.
    key: String,
    given: Vec<Given>,
    held: Vec<Held>,
    synced: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    vouch: Option<Vouch>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Giving {
    schema: String,
    key: String,
    org: String,
    given: Vec<Given>,
    #[serde(skip_serializing_if = "Option::is_none")]
    vouch: Option<Vouch>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Holding {
    synced: String,
    /// The harness that runs there, and whose word it waits for before a newer one.
    harness: String,
    after: Vec<String>,
    held: Vec<Held>,
}

struct Peer {
    id: String,
    org: String,
    given: Vec<Given>,
    vouch: Option<Vouch>,
    holding: Holding,
}

fn load<T: DeserializeOwned + Default>(path: &Path) -> Result<T> {
    let Some(value) = util::read_json(path)? else {
        return Ok(T::default());
    };
    serde_json::from_value(value)
        .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))
}

fn save<T: Serialize>(path: &Path, what: &T) -> Result<()> {
    let value = serde_json::to_value(what).map_err(|error| HarnessError::new(error.to_string()))?;
    util::write_json(path, &value, util::PRIVATE_MODE)
}

fn state_path() -> PathBuf {
    paths::home().join(STATE)
}

fn checkout() -> PathBuf {
    paths::home().join(CHECKOUT)
}

/// Whose word this engineer's settings wait for.
fn waits_for() -> Vec<String> {
    crate::config::load_engineer()
        .map(|config| ids(&config.update.after))
        .unwrap_or_default()
}

/// The ids in a list of names, with or without their `@`.
pub(crate) fn ids(names: &str) -> Vec<String> {
    names
        .split(',')
        .map(|name| name.trim().trim_start_matches('@').to_string())
        .filter(|name| !name.is_empty())
        .collect()
}

fn state() -> Result<State> {
    load(&state_path())
}

/// Git in the checkout. No hook and no signing of the user's runs, nothing asks for a password, and a link in
/// the repository stays a plain file.
fn git(at: &Path, args: &[&str]) -> std::result::Result<String, String> {
    // A git hook of the user's sets these for their repository; the checkout is thrown away and reset here.
    let env = [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_NAMESPACE",
        "GIT_PREFIX",
    ];
    let mut argv = vec!["env"];
    argv.extend(env.iter().flat_map(|name| ["-u", name]));
    let (dir, tree) = (
        format!("--git-dir={}", at.join(".git").display()),
        format!("--work-tree={}", at.display()),
    );
    let program = util::git_program();
    let program = program.to_string_lossy();
    argv.extend([&*program, dir.as_str(), tree.as_str()]);
    let quiet = [
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.symlinks=false",
        "-c",
        "commit.gpgsign=false",
    ];
    let env = [
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_ALLOW_PROTOCOL", "file:git:http:https:ssh"),
    ];
    let env = env.map(|(key, value)| (key.to_string(), value.to_string()));
    let (code, out, error) = util::capture(
        &util::strings(&[&argv[..], &quiet[..], args].concat()),
        at,
        LIMIT,
        &env,
    );
    if code == 0 {
        Ok(out)
    } else {
        Err(util::one_line(&error, 400))
    }
}

fn failed(what: &str, error: String) -> HarnessError {
    HarnessError::new(format!("{what}: {error}"))
}

/// The checkout while this process alone works in it. Git needs it for as long as the network takes, so it has a
/// lock of its own, taken before the state file's where both are needed. The state file's is never held while git
/// runs: whoever passes something on, or takes it back, needs that one now.
struct Checkout {
    at: PathBuf,
    _lock: util::LockGuard,
}

/// Wait until nobody else works in it. They may take minutes, and that is no reason to fail.
fn alone(at: PathBuf, patience: Duration) -> Result<Checkout> {
    let mut lock = util::locked_within(&at, Duration::ZERO)?;
    if lock.is_none() {
        eprintln!(
            "waiting for another harness process that works in {}",
            at.display()
        );
        lock = util::locked_within(&at, patience)?;
    }
    match lock {
        Some(lock) => Ok(Checkout { at, _lock: lock }),
        None => bail!(
            "another harness process has kept {}.lock for {}s",
            at.display(),
            patience.as_secs()
        ),
    }
}

/// The checkout as the repository is now. Nothing in it is anybody's work: what this engineer gives and
/// holds is in their home.
fn refresh(checkout: &Checkout, repository: &str) -> Result<()> {
    let at = &checkout.at;
    if std::fs::symlink_metadata(at).is_ok_and(|meta| !meta.is_dir()) {
        bail!("{} is not a directory", at.display());
    }
    if !at.join(".git").is_dir() {
        std::fs::create_dir_all(at)?;
        git(at, &["init", "-q", "-b", BRANCH]).map_err(|error| failed("git init", error))?;
    }
    git(at, &["clean", "-ffdxq"]).map_err(|error| failed("git clean", error))?;
    let refs = format!("+refs/heads/{BRANCH}:refs/remotes/origin/{BRANCH}");
    let known = git(at, &["ls-remote", "--heads", "--", repository, BRANCH])
        .map_err(|error| failed(repository, error))?;
    if known.trim().is_empty() {
        return Ok(()); // nobody has written yet
    }
    git(at, &["fetch", "-q", "--no-tags", "--", repository, &refs])
        .map_err(|error| failed(repository, error))?;
    git(
        at,
        &[
            "checkout",
            "-q",
            "-f",
            "-B",
            BRANCH,
            &format!("refs/remotes/origin/{BRANCH}"),
        ],
    )
    .map_err(|error| failed("git checkout", error))?;
    Ok(())
}

/// Everybody else in the checkout. A directory that cannot be read is left out, with why.
fn peers(at: &Path, me: &str) -> (Vec<Peer>, Vec<String>) {
    let (mut peers, mut wrong) = (Vec::new(), Vec::new());
    let mut names: Vec<String> = std::fs::read_dir(at)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name != me && *name == util::slugify(name, 60))
        .collect();
    names.sort();
    for id in names {
        let both = load::<Giving>(&at.join(&id).join("given.json"))
            .and_then(|giving| Ok((giving, load::<Holding>(&at.join(&id).join("held.json"))?)));
        match both {
            Ok((giving, holding)) if giving.schema == SCHEMA => peers.push(Peer {
                id,
                org: giving.org,
                given: giving.given,
                vouch: giving.vouch,
                holding,
            }),
            Ok((giving, _)) if giving.schema.is_empty() => {} // not an engineer's
            Ok((giving, _)) => wrong.push(format!(
                "@{id} is not read: it is written as {}",
                util::one_line(&giving.schema, 40)
            )),
            Err(error) => wrong.push(format!(
                "@{id} is not read: {}",
                util::one_line(&error.message, 160)
            )),
        }
    }
    (peers, wrong)
}

fn foreign(org: &str) -> bool {
    worker::current_org().is_some_and(|mine| !org.is_empty() && mine != org)
}

// --- who ----------------------------------------------------------------------------------------------

/// The names in `--to`: those on this machine, still as one list, and the ids behind an `@`.
pub fn addressed(to: &str) -> Result<(String, BTreeSet<String>)> {
    let (there, here): (Vec<&str>, Vec<&str>) = to
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .partition(|name| name.starts_with('@'));
    let ids: BTreeSet<String> = there.iter().map(|name| name[1..].to_string()).collect();
    if !ids.is_empty() {
        if state()?.repository.is_empty() {
            bail!("an `@` name is an engineer on another machine: join the repository you share first, `harness exchange join <repository>`");
        }
        let me = state()?.id;
        let (peers, _) = peers(&checkout(), &me);
        for id in ids.iter().filter(|id| *id != "all") {
            match peers.iter().find(|peer| peer.id == *id) {
                None => bail!("no @{id} in the repository (`harness exchange sync`, then `harness exchange list`)"),
                Some(peer) if foreign(&peer.org) => return Err(HarnessError::refused(format!("@{id} works for another organization: nothing is passed on to them"))),
                Some(_) => {}
            }
        }
    }
    Ok((here.join(","), ids))
}

/// What the human is told when it would leave the machine.
pub fn leaves(ids: &BTreeSet<String>) -> String {
    if ids.is_empty() {
        return String::new();
    }
    let repository = state().map(|state| state.repository).unwrap_or_default();
    let later = if ids.contains("all") {
        "\n  @all is everybody there, and whoever joins later"
    } else {
        ""
    };
    format!("\n  it leaves this machine: everybody who can read {repository} can read it, and its history keeps it{later}")
}

// --- giving -------------------------------------------------------------------------------------------

/// Give it to engineers on other machines, from the next sync on. What was given before is brought up to date.
pub fn give(mut given: Given) -> Result<Vec<String>> {
    if given.to.is_empty() {
        return Ok(Vec::new());
    }
    let _guard = util::locked(&state_path(), util::LOCK_TIMEOUT)?;
    let mut state = state()?;
    let names = given
        .to
        .iter()
        .map(|id| format!("@{id}"))
        .collect::<Vec<_>>()
        .join(", ");
    share::note("exchange.give", &given.name, &names, &given.by);
    if let Some(at) = state
        .given
        .iter()
        .position(|old| old.kind == given.kind && old.name == given.name)
    {
        given.to.extend(state.given.remove(at).to);
    }
    state.given.push(given);
    save(&state_path(), &state)?;
    Ok(vec![format!(
        "{names} get(s) it at their next sync, after yours: `harness exchange sync`."
    )])
}

/// Stop giving it: each machine that took it in removes it at its next sync.
pub fn take_back(kind: Kind, name: &str) -> Result<Vec<String>> {
    let _guard = util::locked(&state_path(), util::LOCK_TIMEOUT)?;
    let mut state = state()?;
    let before = state.given.len();
    state
        .given
        .retain(|given| given.kind != kind || given.name != name);
    if state.given.len() == before {
        return Ok(Vec::new());
    }
    save(&state_path(), &state)?;
    share::note("exchange.take-back", name, "@", "");
    Ok(vec!["Other machines remove it at their next sync, after yours: `harness exchange sync`. The repository's history keeps it.".to_string()])
}

/// For each thing of this kind given to other machines: its name, its text, and a row per engineer who gets
/// it. `now` is what the engineer knows today, by name.
pub fn rows(
    kind: Kind,
    now: &dyn Fn(&str) -> Option<Given>,
) -> Result<Vec<(String, String, String)>> {
    let state = state()?;
    if state.repository.is_empty() || state.given.iter().all(|given| given.kind != kind) {
        return Ok(Vec::new());
    }
    let me = state.id.clone();
    let (peers, _) = peers(&checkout(), &me);
    let mut rows = Vec::new();
    for given in state.given.iter().filter(|given| given.kind == kind) {
        let mine = match now(&given.name) {
            None => "; you no longer hold it: withdraw it",
            Some(mine) if mine.rev() != given.rev() => "; you changed yours since: share it again",
            Some(_) => "",
        };
        for peer in peers
            .iter()
            .filter(|peer| given.is_for(&peer.id) && !foreign(&peer.org))
        {
            let held = peer
                .holding
                .held
                .iter()
                .find(|held| held.from == me && held.kind == kind && held.name == given.name);
            let day = |stamp: &str| util::one_line(stamp.get(..10).unwrap_or("never"), 10);
            let row = match held {
                None if kind == Kind::Skill => format!(
                    "  @{}: not installed, it takes the yes of the human there (last synced {})",
                    peer.id,
                    day(&peer.holding.synced)
                ),
                None => format!(
                    "  @{}: not taken in yet (last synced {})",
                    peer.id,
                    day(&peer.holding.synced)
                ),
                Some(held) if held.own => format!("  @{}: knew it already", peer.id),
                Some(held) if held.gone => format!("  @{}: removed or rewritten there", peer.id),
                Some(held) => {
                    let went = match kind {
                        Kind::Lesson => share::went(
                            held.again,
                            if held.check { "made of it there" } else { "" },
                            held.closed,
                        ),
                        Kind::Memory => "holds it".to_string(),
                        Kind::Playbook => methods::read_there(held.opened),
                        Kind::Skill | Kind::Unknown => "installed".to_string(),
                    };
                    let old = if held.rev == given.rev() {
                        ""
                    } else {
                        "; has not taken in the latest"
                    };
                    format!(
                        "  @{} ({}, since {}, as of {}): {went}{old}",
                        peer.id,
                        util::one_line(&held.called, 60),
                        day(&held.since),
                        day(&peer.holding.synced)
                    )
                }
            };
            rows.push((
                given.name.clone(),
                given.text.clone(),
                format!("{row}{mine}"),
            ));
        }
    }
    Ok(rows)
}

// --- taking in ----------------------------------------------------------------------------------------

/// The copy this engineer holds, if it is still as it was given: its text here.
fn copy(held: &Held) -> bool {
    let (home, giver) = (paths::home(), format!("@{}", held.from));
    let from = format!("{giver}/{}", held.name);
    match held.kind {
        Kind::Lesson => memory::lessons_in(&home).iter().any(|lesson| {
            lesson
                .from
                .as_ref()
                .is_some_and(|from| from.engineer == giver && from.lesson == held.name)
        }),
        Kind::Memory => memory::memories_in(&home)
            .iter()
            .any(|meta| meta.from == from),
        Kind::Playbook => methods::pages_in(&home)
            .iter()
            .any(|page| page.from == from),
        Kind::Skill => held.installed.as_ref().is_some_and(Installed::is_there),
        Kind::Unknown => false,
    }
}

/// Keep what `peer` gives in this home. `held` is the copy it replaces. What it is called here, or as an error
/// the name it is known by already.
fn keep(
    peer: &str,
    given: &Given,
    held: Option<&Held>,
) -> Result<std::result::Result<String, String>> {
    let (home, giver) = (paths::home(), format!("@{peer}"));
    let from = format!("{giver}/{}", given.name);
    let project = if given.project.is_empty() {
        EVERYWHERE
    } else {
        given.project.as_str()
    };
    let now = util::iso(util::now());
    match given.kind {
        Kind::Lesson => {
            if held.is_some() {
                memory::drop_lesson(&home, &giver, &given.name)?;
            }
            let origin = Origin {
                engineer: giver,
                lesson: given.name.clone(),
                run: given.proof.clone(),
                by: given.by.clone(),
            };
            memory::give_lesson(&home, &given.text, project, origin)
        }
        Kind::Memory => {
            let theirs = memory::memories_in(&home);
            if let Some(known) = theirs.iter().find(|meta| {
                held.is_none() && meta.text == given.text.trim() && meta.project == project
            }) {
                return Ok(Err(known.name.clone()));
            }
            let names: Vec<String> = theirs.into_iter().map(|meta| meta.name).collect();
            let name = held
                .map(|held| held.called.clone())
                .unwrap_or_else(|| share::free_name(peer, &util::slugify(&given.name, 60), &names));
            let meta = MemoryMeta {
                name: name.clone(),
                kind: given.sort.clone(),
                project: project.to_string(),
                created: now.clone(),
                updated: now,
                source: given.proof.clone(),
                from,
                text: given.text.clone(),
                ..Default::default()
            };
            memory::put_in(&home, &meta)?;
            Ok(Ok(name))
        }
        Kind::Playbook => {
            let theirs = methods::pages_in(&home);
            if let Some(known) = theirs
                .iter()
                .find(|page| held.is_none() && page.text == given.text.trim())
            {
                return Ok(Err(known.name.clone()));
            }
            let names: Vec<String> = theirs
                .into_iter()
                .map(|page| page.name)
                .chain(methods::shipped())
                .collect();
            let name = held
                .map(|held| held.called.clone())
                .unwrap_or_else(|| share::free_name(peer, &util::slugify(&given.name, 60), &names));
            let since = held.map(|held| held.since.clone()).unwrap_or(now);
            let page = Page {
                name: name.clone(),
                title: given.title.clone(),
                when: given.when.clone(),
                from,
                since,
                text: given.text.trim().to_string(),
            };
            methods::write(&home, &page)?;
            Ok(Ok(name))
        }
        Kind::Skill | Kind::Unknown => bail!("{} is not taken in by a sync", given.name),
    }
}

fn let_go(held: &Held) -> Result<()> {
    let (home, giver) = (paths::home(), format!("@{}", held.from));
    match held.kind {
        Kind::Lesson => memory::drop_lesson(&home, &giver, &held.name).map(|_| ()),
        Kind::Memory => memory::forget(&held.called),
        Kind::Playbook => methods::remove(&held.called),
        Kind::Skill => held.installed.as_ref().map_or(Ok(()), Installed::remove),
        Kind::Unknown => Ok(()),
    }
}

/// Bring what this engineer holds in line with what the others give now.
fn take_in(
    state: &mut State,
    peers: &[Peer],
    unread: &BTreeSet<String>,
    me: &str,
) -> Result<Vec<String>> {
    let mut said = Vec::new();
    for held in &mut state.held {
        held.gone = held.gone || (!held.own && !copy(held));
    }
    // Taken back, or their whole directory is gone. A directory that cannot be read says nothing either way.
    let mut kept = Vec::new();
    for held in std::mem::take(&mut state.held) {
        let peer = peers
            .iter()
            .find(|peer| peer.id == held.from && !foreign(&peer.org));
        let still = unread.contains(&held.from)
            || peer.is_some_and(|peer| {
                peer.given.iter().any(|given| {
                    given.kind == held.kind && given.name == held.name && given.is_for(me)
                })
            });
        if still {
            kept.push(held);
        } else if !held.gone && !held.own {
            let what = format!(
                "@{} took {} back ({} here)",
                held.from, held.name, held.called
            );
            match let_go(&held) {
                Ok(()) => said.push(format!("{what}.")),
                Err(error) => {
                    said.push(format!(
                        "{what}, but it could not be removed: {}",
                        error.message
                    ));
                    kept.push(held);
                }
            }
        }
    }
    state.held = kept;
    for peer in peers.iter().filter(|peer| !foreign(&peer.org)) {
        for given in peer.given.iter().filter(|given| given.is_for(me)) {
            let name = util::one_line(&given.name, 60);
            if !given.sound() {
                said.push(format!("@{} gives {name}: not taken in, it is too long, not plain, or of a kind this harness does not know.", peer.id));
                continue;
            }
            let at = state.held.iter().position(|held| {
                held.from == peer.id && held.kind == given.kind && held.name == given.name
            });
            let held = at.map(|at| state.held[at].clone());
            // Removed or rewritten here: whoever did that decided.
            if held
                .as_ref()
                .is_some_and(|held| held.gone || held.rev == given.rev())
            {
                continue;
            }
            // It acts here: that takes this machine's human, for each content.
            if given.kind == Kind::Skill {
                let reference = format!("{}/{}@{}", peer.id, given.name, given.rev());
                let what = if held.is_some() {
                    "changed, and the new content"
                } else {
                    "is a skill, and"
                };
                said.push(format!(
                    "From @{}: {name} {what} waits for your yes: `harness skill show {reference}`.",
                    peer.id
                ));
                continue;
            }
            // What was this engineer's own before is no copy to replace.
            let held = held.filter(|held| !held.own);
            let (called, own) = match keep(&peer.id, given, held.as_ref())? {
                Ok(called) => (called, false),
                Err(known) => (known, true),
            };
            said.push(match &held {
                _ if own => format!("From @{}: {name}, known here already as {called}.", peer.id),
                None => format!("From @{}: {name}, here {called}.", peer.id),
                Some(_) => format!("From @{}: {name} changed, {called} is up to date.", peer.id),
            });
            let since = held
                .map(|held| held.since)
                .unwrap_or_else(|| util::iso(util::now()));
            let new = Held {
                from: peer.id.clone(),
                kind: given.kind,
                name: given.name.clone(),
                called,
                since,
                rev: given.rev(),
                own,
                ..Default::default()
            };
            match at {
                Some(at) => state.held[at] = new,
                None => state.held.push(new),
            }
        }
    }
    Ok(said)
}

/// What came of each thing here: numbers only, no text of this engineer's.
fn count(state: &mut State) {
    let home = paths::home();
    let lessons = memory::lessons_in(&home);
    let lines = journal::all_in(&home);
    for held in state.held.iter_mut().filter(|held| !held.gone && !held.own) {
        let giver = format!("@{}", held.from);
        match held.kind {
            Kind::Lesson => {
                let Some(lesson) = lessons.iter().find(|lesson| {
                    lesson
                        .from
                        .as_ref()
                        .is_some_and(|from| from.engineer == giver && from.lesson == held.name)
                }) else {
                    continue;
                };
                (held.again, held.check, held.closed) = (
                    lesson.count - 1,
                    !lesson.promoted.is_empty(),
                    share::closed_since(&home, lesson),
                );
            }
            Kind::Playbook => held.opened = methods::opens(&lines, &held.called, &held.since),
            Kind::Memory | Kind::Skill | Kind::Unknown => {}
        }
    }
}

// --- skills -------------------------------------------------------------------------------------------

/// Who passed on the skill that is installed here under this name.
pub(crate) fn skill_from(called: &str) -> Result<Option<String>> {
    let held = state()?
        .held
        .into_iter()
        .find(|held| held.kind == Kind::Skill && held.called == called && !held.gone && copy(held));
    Ok(held.map(|held| held.from))
}

/// Skills others give this engineer that nobody here said yes to, or not to this content. Each is named with
/// its content: `ada/pdf@…`.
pub(crate) fn skills_waiting() -> Result<Vec<(String, Given)>> {
    let state = state()?;
    if state.repository.is_empty() {
        return Ok(Vec::new());
    }
    let mut waiting = Vec::new();
    for peer in peers(&checkout(), &state.id)
        .0
        .into_iter()
        .filter(|peer| !foreign(&peer.org))
    {
        for given in peer
            .given
            .into_iter()
            .filter(|given| given.kind == Kind::Skill && given.is_for(&state.id) && given.sound())
        {
            let held = state.held.iter().find(|held| {
                held.kind == Kind::Skill && held.from == peer.id && held.name == given.name
            });
            if held.is_none_or(|held| !held.gone && held.rev != given.rev()) {
                waiting.push((format!("{}/{}@{}", peer.id, given.name, given.rev()), given));
            }
        }
    }
    Ok(waiting)
}

/// The skill a reference names, if that is still its content.
pub(crate) fn offered(reference: &str) -> Result<Given> {
    let state = state()?;
    let named = reference
        .trim_start_matches('@')
        .split_once('/')
        .and_then(|(peer, rest)| Some((peer, rest.split_once('@')?)));
    let Some((from, (name, rev))) = named else {
        bail!("name it as `harness skill list` does: <engineer>/<skill>@<content>")
    };
    let peer = peers(&checkout(), &state.id)
        .0
        .into_iter()
        .find(|peer| peer.id == from && !foreign(&peer.org));
    let given = peer.and_then(|peer| {
        peer.given.into_iter().find(|given| {
            given.kind == Kind::Skill
                && given.name == name
                && given.is_for(&state.id)
                && given.sound()
        })
    });
    let Some(given) = given else {
        bail!("@{from} passes on no skill {name} to this engineer (`harness exchange sync`, then `harness skill list`)")
    };
    if given.rev() != rev {
        bail!(
            "{name} changed since: `harness skill show {from}/{name}@{}` shows what it is now",
            given.rev()
        );
    }
    Ok(given)
}

/// Install what `reference` names into `roots`, on the human's word.
pub(crate) fn accept(reference: &str, roots: &[PathBuf], by: &str) -> Result<Vec<String>> {
    let _checkout = alone(checkout(), PATIENCE)?;
    let given = offered(reference)?;
    let _guard = util::locked(&state_path(), util::LOCK_TIMEOUT)?;
    let from = reference
        .trim_start_matches('@')
        .split('/')
        .next()
        .unwrap_or("")
        .to_string();
    let mut state = state()?;
    let at = state
        .held
        .iter()
        .position(|held| held.kind == Kind::Skill && held.from == from && held.name == given.name);
    // One that was removed or rewritten here is no copy to write over.
    let old = at
        .map(|at| state.held.remove(at))
        .filter(|held| !held.gone && copy(held));
    let before = old
        .as_ref()
        .and_then(|held| held.installed.clone())
        .unwrap_or_default();
    let called = old
        .as_ref()
        .map(|held| held.called.clone())
        .unwrap_or_else(|| share::free_name(&from, &given.name, &skills::taken(roots)));
    let (installed, done) = skills::install(&given, &called, roots, &before);
    if installed.places.is_empty() {
        done?;
        bail!("nothing was written: {called} was changed in every place");
    }
    let places: Vec<String> = installed
        .places
        .iter()
        .map(|place| place.display().to_string())
        .collect();
    let since = old
        .map(|held| held.since)
        .unwrap_or_else(|| util::iso(util::now()));
    state.held.push(Held {
        from: from.clone(),
        kind: Kind::Skill,
        name: given.name.clone(),
        called: called.clone(),
        since,
        rev: given.rev(),
        installed: Some(installed),
        ..Default::default()
    });
    save(&state_path(), &state)?;
    journal::log(
        "skill.accept",
        None,
        vec![("skill", Value::from(reference)), ("by", Value::from(by))],
    );
    done?;
    Ok(vec![
        format!("Installed {called}, from @{from}: {}.", places.join(", ")),
        "An agent tool finds it from its next session on. To be rid of it, remove the directory: a sync does not put it back.".to_string(),
    ])
}

// --- joining and syncing ------------------------------------------------------------------------------

/// The address as this machine will store it: a local path is made absolute.
pub fn named_repository(repository: &str) -> Result<String> {
    let repository = repository.trim();
    if repository.is_empty()
        || repository.starts_with('-')
        || repository.chars().any(|c| c.is_control())
    {
        bail!("name the git repository: an address `git clone` takes");
    }
    if repository.split_once("://").is_some_and(|(_, rest)| {
        rest.split('/').next().is_some_and(|host| {
            host.split_once('@')
                .is_some_and(|(user, _)| user.contains(':') || repository.starts_with("http"))
        })
    }) {
        bail!("a password or token in the address would be written down: let git's own credential store or SSH hold it");
    }
    // A path is meant from here; git is run from the checkout.
    let local = paths::expand_user(repository);
    Ok(if !repository.contains("://") && local.exists() {
        util::realpath(&local).display().to_string()
    } else {
        repository.to_string()
    })
}

/// Where this engineer is joined, or empty.
pub fn repository() -> Result<String> {
    Ok(state()?.repository)
}

// Engineer ids include the host and can be longer than an exchange name.
// Keep long ids with the same prefix distinct without changing an explicit --as.
fn default_name(engineer: &str) -> String {
    let limit = crate::machine::LONGEST_NAME;
    let name = util::slugify(engineer, 60);
    if name.len() <= limit {
        return name;
    }
    let suffix = util::digest(engineer, 12);
    format!(
        "{}-{suffix}",
        util::slugify(engineer, limit - suffix.len() - 1)
    )
}

/// Join the repository through which engineers on other machines are reached. `by` is the human's word,
/// or `team` when the team's owner set the repository.
pub fn join(repository: &str, name: &str, by: &str) -> Result<Vec<String>> {
    let repository = named_repository(repository)?;
    let id = match (state()?.id, name) {
        (known, _) if !known.is_empty() => known,
        (_, "") => default_name(&tasks::me()?),
        (_, name) => name.trim_start_matches('@').to_string(),
    };
    if id == "all" || crate::machine::check_name(&id).is_err() {
        bail!("say what others there call this engineer: `--as <name>`, in lower-case letters, digits and dashes");
    }
    if by.is_empty() {
        return Err(HarnessError::refused(format!(
            "joining is the human's to say. Tell them this, then name their message (--from M-n):\n  \
             {repository}, as @{id} (another name: --as)\n  whoever can read it reads what is passed on to other machines; whoever can push to it can put text in front of this engineer's agents.\n  \
             It should be private, and for this alone."
        )));
    }
    {
        let checkout = alone(checkout(), PATIENCE)?;
        // Whoever changes the repository, the id or the key has the checkout, so what this says of them stays true.
        let before = state()?;
        if !before.repository.is_empty() && before.repository != repository {
            bail!(
                "joined to {} already: `harness exchange leave` first",
                before.repository
            );
        }
        refresh(&checkout, &repository)?;
        let there: Giving = load(&checkout.at.join(&id).join("given.json"))?;
        if !there.key.is_empty() && there.key != before.key {
            bail!("@{id} in that repository is another engineer: join with a name of your own, `--as <name>`");
        }
        let _guard = util::locked(&state_path(), util::LOCK_TIMEOUT)?;
        let mut state = state()?;
        if state.key.is_empty() {
            state.key = util::random_hex(16)?;
        }
        state.repository = repository.clone();
        state.id = id;
        save(&state_path(), &state)?;
        journal::log(
            "exchange.join",
            None,
            vec![
                ("repository", Value::from(repository.as_str())),
                ("by", Value::from(by)),
            ],
        );
    }
    let mut said = vec![format!("Joined {repository} as @{}.", state()?.id)];
    said.extend(sync()?);
    Ok(said)
}

/// Write this engineer's directory and push it, on top of whatever others pushed meanwhile.
fn publish(checkout: &Checkout, repository: &str, id: &str, leaving: bool) -> Result<bool> {
    let at = &checkout.at;
    let mut last = String::new();
    for _ in 0..TRIES {
        refresh(checkout, repository)?;
        // As it is now, at every try: what was taken back while git was busy must not go out.
        let state = state()?;
        let mine = at.join(id);
        if leaving {
            let _ = std::fs::remove_dir_all(&mine);
        } else {
            if std::fs::symlink_metadata(&mine).is_ok_and(|meta| !meta.is_dir()) {
                bail!("{id} in the repository is not a directory");
            }
            std::fs::create_dir_all(&mine)?;
            let giving = Giving {
                schema: SCHEMA.to_string(),
                key: state.key.clone(),
                org: worker::current_org().unwrap_or_default(),
                given: state.given.clone(),
                vouch: state.vouch.clone(),
            };
            let held = state
                .held
                .iter()
                .map(|held| Held {
                    installed: None,
                    ..held.clone()
                })
                .collect();
            let holding = Holding {
                synced: state.synced.clone(),
                harness: crate::VERSION.to_string(),
                after: waits_for(),
                held,
            };
            save(&mine.join("given.json"), &giving)?;
            save(&mine.join("held.json"), &holding)?;
        }
        git(at, &["add", "-A", "--", "."]).map_err(|error| failed("git add", error))?;
        if git(at, &["diff", "--cached", "--quiet"]).is_ok() {
            return Ok(false);
        }
        let (name, mail) = (
            format!("user.name={id}"),
            "user.email=harness@localhost.invalid",
        );
        let what = if leaving {
            format!("{id} left")
        } else {
            format!(
                "{id}: gives {}, holds {}",
                state.given.len(),
                state.held.len()
            )
        };
        git(at, &["-c", &name, "-c", mail, "commit", "-q", "-m", &what])
            .map_err(|error| failed("git commit", error))?;
        match git(
            at,
            &[
                "push",
                "-q",
                "--",
                repository,
                &format!("HEAD:refs/heads/{BRANCH}"),
            ],
        ) {
            Ok(_) => return Ok(true),
            Err(error) => last = error,
        }
    }
    Err(failed(&format!("not pushed to {repository}"), last))
}

/// Take in what others give, and hand over what this engineer gives and what came of theirs.
pub fn sync() -> Result<Vec<String>> {
    let checkout = alone(checkout(), PATIENCE)?;
    let State {
        repository, id: me, ..
    } = state()?;
    if repository.is_empty() {
        bail!("not joined to a repository yet: `harness exchange join <repository>`");
    }
    refresh(&checkout, &repository)?;
    let (peers, wrong) = peers(&checkout.at, &me);
    let unread: BTreeSet<String> = wrong
        .iter()
        .filter_map(|line| line.strip_prefix('@')?.split(' ').next())
        .map(str::to_string)
        .collect();
    let mut said = wrong;
    let (state, taken) = {
        let _guard = util::locked(&state_path(), util::LOCK_TIMEOUT)?;
        // Read only now: more may have been given, or taken back, while git ran.
        let mut state = state()?;
        let taken = take_in(&mut state, &peers, &unread, &me);
        count(&mut state);
        state.synced = util::iso(util::now());
        // What was taken in is written down even when the rest fails, or it would be taken in twice.
        save(&state_path(), &state)?;
        (state, taken)
    };
    said.extend(taken?);
    let given = checkout.at.join(&me).join("given.json");
    // The first publish is this engineer arriving. Followers have to hear that, or `@name`
    // stays unknown until somebody syncs by hand. Later syncs rewrite the holding time, and
    // noticing those would make every follower sync, publish, and notice again.
    let appeared = !given.is_file();
    let before: Giving = load(&given).unwrap_or_default();
    let pushed = publish(&checkout, &repository, &me, false)?;
    if pushed && crate::team::State::joined(&paths::home()) {
        let after: Giving = load(&given).unwrap_or_default();
        let mut to: BTreeSet<String> = BTreeSet::new();
        if appeared {
            to.insert("all".to_string());
        }
        for given in after
            .given
            .iter()
            .filter(|given| !before.given.contains(given))
        {
            to.extend(given.to.iter().cloned());
        }
        for gone in before
            .given
            .iter()
            .filter(|gone| !after.given.contains(gone))
        {
            to.extend(gone.to.iter().cloned());
        }
        if before.vouch != after.vouch {
            to.insert("all".to_string());
        }
        if !to.is_empty() {
            let commit = git(&checkout.at, &["rev-parse", "HEAD"]).unwrap_or_default();
            let to: Vec<String> = to.into_iter().collect();
            let _ = crate::team::features::notice(&paths::home(), commit.trim(), &to);
        }
    }
    let others = peers.iter().filter(|peer| !foreign(&peer.org)).count();
    said.extend(waiters(&state, &peers));
    said.push(format!(
        "Synced: {others} other(s) there, {} given, {} held.",
        state.given.len(),
        state
            .held
            .iter()
            .filter(|held| !held.gone && !held.own)
            .count()
    ));
    journal::log(
        "exchange.sync",
        None,
        vec![
            ("held", Value::from(state.held.len())),
            ("given", Value::from(state.given.len())),
        ],
    );
    Ok(said)
}

/// Who is there, and when each last synced.
pub fn list() -> Result<String> {
    let state = state()?;
    if state.repository.is_empty() {
        return Ok("Not joined to a repository. `harness exchange join <repository>` reaches engineers on other machines.".to_string());
    }
    let me = state.id.clone();
    let (peers, wrong) = peers(&checkout(), &me);
    let mut out = vec![format!(
        "@{me} (this engineer) in {}, as of the sync at {}",
        state.repository, state.synced
    )];
    for peer in peers {
        let to_me = peer.given.iter().filter(|given| given.is_for(&me)).count();
        let what = if foreign(&peer.org) {
            "works for another organization: not read".to_string()
        } else {
            format!(
                "last synced {}, gives you {to_me}{}",
                util::one_line(&peer.holding.synced, 30),
                runs(&peer)
            )
        };
        out.push(format!("  @{}: {what}", peer.id));
    }
    out.extend(wrong.into_iter().map(|line| format!("  {line}")));
    Ok(out.join("\n"))
}

fn runs(peer: &Peer) -> String {
    let vouch = peer.vouch.as_ref().map(|vouch| {
        format!(
            ", vouches for {} ({} task(s) closed with it)",
            util::one_line(&vouch.version, 20),
            vouch.closed
        )
    });
    let harness = util::one_line(&peer.holding.harness, 20);
    let runs = if harness.is_empty() {
        String::new()
    } else {
        format!("; harness {harness}")
    };
    format!("{runs}{}", vouch.unwrap_or_default())
}

// --- the word on a release ----------------------------------------------------------------------------

pub fn joined() -> Result<bool> {
    Ok(!state()?.repository.is_empty())
}

/// Machines that wait for this engineer's word on the release that runs here.
fn waiters(state: &State, peers: &[Peer]) -> Option<String> {
    if state
        .vouch
        .as_ref()
        .is_some_and(|vouch| vouch.version == crate::VERSION)
    {
        return None;
    }
    let newer = |peer: &&Peer| {
        crate::update::stable(&peer.holding.harness) < crate::update::stable(crate::VERSION)
    };
    let waits = |peer: &&Peer| !foreign(&peer.org) && peer.holding.after.contains(&state.id);
    let names: Vec<String> = peers
        .iter()
        .filter(waits)
        .filter(newer)
        .map(|peer| format!("@{}", peer.id))
        .collect();
    (!names.is_empty()).then(|| {
        format!("Waiting for your word on harness {}: {}. How it did here: `harness self trial`; let them have it: `harness self vouch`.", crate::VERSION, names.join(", "))
    })
}

pub fn waiting() -> Result<Option<String>> {
    let state = state()?;
    if state.repository.is_empty() {
        return Ok(None);
    }
    Ok(waiters(&state, &peers(&checkout(), &state.id).0))
}

pub fn vouch(version: &str, closed: usize, by: &str) -> Result<Vec<String>> {
    let _guard = util::locked(&state_path(), util::LOCK_TIMEOUT)?;
    let mut state = state()?;
    state.vouch = Some(Vouch {
        version: version.to_string(),
        at: util::iso(util::now()),
        by: by.to_string(),
        closed,
    });
    save(&state_path(), &state)?;
    journal::log(
        "exchange.vouch",
        None,
        vec![("version", Value::from(version)), ("by", Value::from(by))],
    );
    Ok(vec![
        format!("You vouch for harness {version}. Hand it over: `harness exchange sync`."),
        format!("Machines that wait for @{} (`[update] after`) install it within an hour of use. Take it back: `harness self vouch --withdraw`.", state.id),
    ])
}

/// Take the word on a release back; on any, when none is named. Nothing when it was not given.
pub fn unvouch(version: Option<&str>) -> Result<Option<String>> {
    if !joined()? {
        return Ok(None);
    }
    let _guard = util::locked(&state_path(), util::LOCK_TIMEOUT)?;
    let mut state = state()?;
    let Some(vouch) = state
        .vouch
        .take_if(|vouch| version.is_none_or(|version| version == vouch.version))
    else {
        return Ok(None);
    };
    save(&state_path(), &state)?;
    journal::log(
        "exchange.unvouch",
        None,
        vec![("version", Value::from(vouch.version.as_str()))],
    );
    Ok(Some(format!(
        "You no longer vouch for harness {}. Hand that over: `harness exchange sync`. Machines that have it are told so; they do not go back by themselves.",
        vouch.version
    )))
}

/// What each of `names` vouches for now, as the repository `home` is joined to says it. It only reads: what
/// they pass on is taken in by `sync`.
pub(crate) fn vouched(home: &Path, names: &[String]) -> Result<Vec<Option<String>>> {
    let checkout = alone(home.join(CHECKOUT), PATIENCE)?;
    let state: State = load(&home.join(STATE))?;
    if state.repository.is_empty() {
        bail!("[update] after names an engineer on another machine: `harness exchange join <repository>` first");
    }
    refresh(&checkout, &state.repository)?;
    let (peers, _) = peers(&checkout.at, &state.id);
    let mut words = Vec::new();
    for name in names {
        let Some(peer) = peers.iter().find(|peer| peer.id == *name) else {
            bail!(
                "[update] after names @{name}, who cannot be read in {}",
                state.repository
            )
        };
        words.push(peer.vouch.as_ref().map(|vouch| vouch.version.clone()));
    }
    Ok(words)
}

/// Leave: this engineer's directory goes, and what others gave goes from here.
pub fn leave() -> Result<Vec<String>> {
    let checkout = alone(checkout(), PATIENCE)?;
    let State { repository, id, .. } = state()?;
    if repository.is_empty() {
        bail!("not joined to a repository");
    }
    publish(&checkout, &repository, &id, true)?;
    let _guard = util::locked(&state_path(), util::LOCK_TIMEOUT)?;
    let mut said = take_in(&mut state()?, &[], &BTreeSet::new(), &id)?;
    said.push(format!(
        "Left {repository}. Its history keeps what was passed on."
    ));
    std::fs::remove_dir_all(&checkout.at)?;
    std::fs::remove_file(state_path())?;
    journal::log(
        "exchange.leave",
        None,
        vec![("repository", Value::from(repository.as_str()))],
    );
    Ok(said)
}

/// Rows by the name of the thing, for a page that also has rows of its own.
pub fn merge(into: &mut BTreeMap<String, Vec<String>>, rows: Vec<(String, String, String)>) {
    for (name, _, row) in rows {
        into.entry(name).or_default().push(row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_host_names_fit_the_exchange_without_losing_their_distinction() {
        let prefix = "a".repeat(crate::machine::LONGEST_NAME);
        assert_eq!(default_name(&prefix), prefix);
        let first = default_name(&format!("{prefix}-one"));
        let second = default_name(&format!("{prefix}-two"));
        assert_ne!(first, second);
        for name in [first, second] {
            assert_eq!(crate::machine::check_name(&name).unwrap(), name);
        }
    }

    #[test]
    fn a_checkout_nobody_gives_back_is_an_error_that_names_its_lock() {
        let dir = util::TempDir::new("exchange-stuck-").unwrap();
        let at = dir.path().join(CHECKOUT);
        let stuck = alone(at.clone(), Duration::ZERO).unwrap();
        let refused = alone(at.clone(), Duration::ZERO)
            .err()
            .expect("two processes had the checkout to themselves");
        assert!(
            refused.message.contains("exchange.lock"),
            "{}",
            refused.message
        );
        drop(stuck);
        assert!(alone(at, Duration::ZERO).is_ok());
    }
}
