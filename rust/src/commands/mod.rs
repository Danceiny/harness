//! The commands behind the command line. Each takes the parsed arguments and returns an exit code.
//!
//! Two things live here because every command needs them and none may get them wrong. [`say`] is
//! the one way a command prints, so a test and the recorded corpus see the same bytes. [`human`]
//! is the gate in front of every decision that is the human's: the library decides nothing about
//! who is calling, so the command must ask first.
pub mod archive;
pub mod distill;
pub mod documents;
pub mod evolve;
pub mod gates;
pub mod loopx;
pub mod mcp;
pub mod memory;
pub mod packs;
pub mod peer;
pub mod poteto;
pub mod project;
mod relations;
pub(crate) mod resource;
pub use resource::recovery::worker as cache_recovery_worker;
pub mod route;
pub mod secret;
pub mod session;
pub mod team;
mod test_report;
pub mod testbed;
pub mod work;
pub mod worker;

use std::cell::RefCell;

use crate::auth;
use crate::cli::Args;
use crate::paths::{self, Project};
use crate::util::{self, HarnessError, Result};

/// An error that is just a message (the same constructor the `bail!` macro reaches for).
use crate::bail;

/// The command in whichever file serves it; `None` when no file does. The order is the order the
/// files were ported in; a path is served by one file only.
pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    // Field work and the method library can start from a directory without a project.
    if name.starts_with("field ") || name.starts_with("methods ") {
        return packs::dispatch(name, args);
    }
    // Machine-wide, even with a broken project. Never recreate a gate pointer on exit.
    if name == "uninstall" || name.starts_with("telemetry ") {
        return work::dispatch(name, args);
    }
    // What a command reads and writes, it finds by the name of the checkout.
    let first_id =
        name == "init" && !args.opt("id").is_empty() && !args.flag("accept") && !args.flag("force");
    if let Err(error) = crate::projects::settled_for(first_id) {
        return Some(Err(error));
    }
    // Count what this command writes under the engineer home from zero: a command that only reads
    // writes nothing, not even the stop gate's pointer (issue #454, `crate::gate_home`).
    util::forget_writes();
    let result = resource::dispatch(name, args)
        .or_else(|| project::dispatch(name, args))
        .or_else(|| work::dispatch(name, args))
        .or_else(|| worker::dispatch(name, args))
        .or_else(|| secret::dispatch(name, args))
        .or_else(|| testbed::dispatch(name, args))
        .or_else(|| gates::dispatch(name, args))
        .or_else(|| evolve::dispatch(name, args))
        .or_else(|| route::dispatch(name, args))
        .or_else(|| relations::dispatch(name, args))
        .or_else(|| memory::dispatch(name, args))
        .or_else(|| packs::dispatch(name, args))
        .or_else(|| session::dispatch(name, args))
        .or_else(|| distill::dispatch(name, args))
        .or_else(|| loopx::dispatch(name, args))
        .or_else(|| documents::dispatch(name, args))
        .or_else(|| poteto::dispatch(name, args))
        .or_else(|| archive::dispatch(name, args))
        .or_else(|| mcp::dispatch(name, args))
        .or_else(|| peer::dispatch(name, args))
        .or_else(|| team::dispatch(name, args));
    // A session working in its own temporary home points the stop gate there, so the records it
    // wrote and the gate that reads them agree; a command that left the home untouched does not.
    crate::gate_home::record_current();
    result
}

/// Exit codes, as the Python's were.
pub const EXIT_OK: i32 = util::EXIT_OK;
pub const EXIT_ERROR: i32 = util::EXIT_ERROR;
/// The command says the tree is not done.
pub const EXIT_NOT_DONE: i32 = 2;

thread_local! {
    static SINK: RefCell<Option<Box<dyn FnMut(&str)>>> = const { RefCell::new(None) };
}

/// Write one line, the way Python's `say` wrote to stdout — or to whatever a test put in its place.
pub fn say(text: &str) {
    let mut written = false;
    SINK.with(|sink| {
        if let Some(sink) = sink.borrow_mut().as_mut() {
            sink(text);
            written = true;
        }
    });
    if !written {
        println!("{text}");
    }
}

/// Keeps what [`say`] prints while it lives.
#[derive(Default)]
pub struct Captured(Vec<String>);
pub type Capture = std::rc::Rc<std::cell::RefCell<Captured>>;

impl Captured {
    /// Every line printed so far.
    pub fn lines(&self) -> &[String] {
        &self.0
    }

    /// The lines joined the way a terminal shows them.
    pub fn text(&self) -> String {
        self.0.join("\n")
    }
}

/// From here on [`say`] writes into the returned cell instead of stdout, until the guard is dropped.
pub fn capture() -> (Capture, impl Drop) {
    let cell: Capture = Default::default();
    let writer = cell.clone();
    SINK.with(|sink| {
        *sink.borrow_mut() = Some(Box::new(move |line: &str| {
            writer.borrow_mut().0.push(line.to_string());
        }));
    });
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            SINK.with(|sink| {
                *sink.borrow_mut() = None;
            });
        }
    }
    (cell, Restore)
}

/// The project a command runs in: the working directory's repository, `--project <id>`, or the
/// engineer's current project, in that order after `HARNESS_PROJECT` (→ [`crate::projects`]). An
/// error when there is none, naming how to select one.
///
/// Always constructible, as the model says: a repository needs nothing installed, so what is
/// checked, proven or recorded in one is found where it is, with or without a contract — only
/// outside any repository, and with no current project, is there nothing to run against. A command
/// that writes from the contract (`delegate`, `drive`) asks for one explicitly
/// ([`adopted_project`]).
pub fn project() -> Result<Project> {
    let resolved = crate::projects::resolution();
    match resolved.project {
        Some(project) => Ok(project),
        None => Err(HarnessError::new(crate::projects::not_inside_message(
            &resolved.note,
        ))),
    }
}

/// The project when there is one that was adopted; `None` anywhere else.
pub fn maybe_project() -> Option<Project> {
    crate::projects::resolution()
        .project
        .filter(|project| project.initialized())
}

/// The project a read-only command reads from, with the id its engineer-home state is stored under
/// (the registry's id when reached through `--project` or `current-project`, else the contract's or
/// derived id). None when there is no project context at all.
pub fn read_project() -> Option<(Project, String)> {
    let resolved = crate::projects::resolution();
    let project = resolved.project?;
    Some((project, resolved.project_id))
}

/// The project a command that acts on a code tree runs in: resolved like [`project`], and it must
/// have adopted harness (`run \`harness init\` there` otherwise).
pub fn adopted_project() -> Result<Project> {
    let resolved = crate::projects::resolution();
    let Some(project) = resolved.project else {
        return Err(HarnessError::new(crate::projects::not_inside_message(
            &resolved.note,
        )));
    };
    if !project.initialized() {
        bail!(
            "{} has no {}/{} yet: run `harness init` there",
            project.root.display(),
            paths::PROJECT_DIR,
            paths::PROJECT_CONFIG
        );
    }
    Ok(project)
}

/// The whole id of the task `--task` names; empty when it names none. What is kept or looked up under the words as
/// typed belongs to no task, and nothing says so.
pub fn task_arg(args: &Args) -> Result<String> {
    match args.given("task").unwrap_or_default() {
        "" => Ok(String::new()),
        named => Ok(crate::tasks::resolve(named)?.id),
    }
}

/// A session harness delegated to, or drives turn by turn: neither is the human.
pub fn is_agent() -> bool {
    std::env::var("HARNESS_DELEGATED").unwrap_or_default() == "1"
        || std::env::var("HARNESS_DRIVEN").unwrap_or_default() == "1"
}

/// Who is answering. Refuses when this process cannot be the human — an agent's session, or a
/// shell an agent started, whatever terminal it holds. The refusal is exit 4.
pub fn human(action: &str) -> Result<String> {
    if is_agent() {
        return Err(HarnessError::refused(format!(
            "{action} is the human's decision; an agent session cannot make it"
        )));
    }
    let channel = auth::human_channel();
    if channel.is_empty() {
        let origin = auth::agent_origin();
        return Err(HarnessError::refused(format!(
            "{action} is the human's decision: run it in your own terminal ({}). In a chat, send `approve \
             <request id>` or `deny <request id>` as a message of its own instead.",
            if origin.is_empty() {
                "this process has no terminal"
            } else {
                &origin
            }
        )));
    }
    Ok(channel)
}

/// What an agent session may not do to harness itself. An installer without a terminal may: it is
/// not an agent.
pub fn not_an_agent(action: &str) -> Result<()> {
    let origin = if is_agent() {
        "this is a delegated or driven session".to_string()
    } else {
        auth::agent_origin()
    };
    if origin.is_empty() {
        return Ok(());
    }
    Err(HarnessError::refused(format!(
        "{action} is the human's to do, in a terminal of their own ({origin})."
    )))
}

/// One command file as text: the commands (not their tests) and what its dispatch table
/// serves — each arm's paths and the function it calls.
#[cfg(test)]
pub(crate) struct Scanned {
    pub(crate) file: &'static str,
    pub(crate) text: &'static str,
    /// Each dispatch arm: the paths it serves and the function it calls.
    pub(crate) served: Vec<(Vec<String>, String)>,
}

#[cfg(test)]
pub(crate) fn scan() -> Vec<Scanned> {
    use fancy_regex::Regex;
    let sources: [(&str, &str); 21] = [
        ("archive.rs", include_str!("archive.rs")),
        ("distill.rs", include_str!("distill.rs")),
        ("documents.rs", include_str!("documents.rs")),
        ("evolve.rs", include_str!("evolve.rs")),
        ("gates.rs", include_str!("gates.rs")),
        ("loopx.rs", include_str!("loopx.rs")),
        ("mcp.rs", include_str!("mcp.rs")),
        ("memory.rs", include_str!("memory.rs")),
        ("packs.rs", include_str!("packs.rs")),
        ("peer.rs", include_str!("peer.rs")),
        ("poteto.rs", include_str!("poteto.rs")),
        ("project.rs", include_str!("project.rs")),
        ("relations.rs", include_str!("relations.rs")),
        ("resource.rs", include_str!("resource.rs")),
        ("route.rs", include_str!("route.rs")),
        ("secret.rs", include_str!("secret.rs")),
        ("session.rs", include_str!("session.rs")),
        ("team.rs", include_str!("team.rs")),
        ("testbed.rs", include_str!("testbed.rs")),
        ("work.rs", include_str!("work.rs")),
        ("worker.rs", include_str!("worker.rs")),
    ];
    // rustfmt wraps a long arm as `=> { cmd_… }`; the scan has to read that form too.
    let served = Regex::new(
        r#"((?:"[a-z][a-z -]*"\s*\|\s*)*"[a-z][a-z -]*")\s*=>\s*(?:\{\s*)?(?:Some\()?\s*(cmd_\w+)"#,
    )
    .unwrap();
    let quoted = Regex::new(r#""([^"]+)""#).unwrap();
    sources
        .into_iter()
        .map(|(file, text)| {
            let text = text.split("#[cfg(test)]").next().unwrap_or("");
            let served = served
                .captures_iter(text)
                .flatten()
                .filter_map(|found| {
                    let paths: Vec<String> = quoted
                        .captures_iter(found.get(1)?.as_str())
                        .flatten()
                        .map(|path| path[1].to_string())
                        .collect();
                    Some((paths, found.get(2)?.as_str().to_string()))
                })
                .collect();
            Scanned { file, text, served }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    /// This test process is started by an agent tool on some machines: every marker is cleared
    /// first, so the test decides what the process is.
    fn plain(home: &mut Home) {
        for marker in auth::AGENT_MARKERS {
            home.set_more(marker, "");
        }
        for name in [
            "HARNESS_DELEGATED",
            "HARNESS_DRIVEN",
            "HARNESS_HUMAN_CHANNEL",
        ] {
            home.set_more(name, "");
        }
    }

    /// Every path the dispatch tables serve is a command the grammar declares. Read from the
    /// tables, so a command added to one is checked here by itself.
    #[test]
    fn every_served_path_is_in_the_grammar() {
        let mut counted = 0;
        for scanned in scan() {
            for (paths, function) in &scanned.served {
                for path in paths {
                    counted += 1;
                    assert!(
                        crate::cli::destinations(path).is_some(),
                        "{}: `{path}` is dispatched to {function} but not in the grammar",
                        scanned.file
                    );
                }
            }
        }
        assert!(
            counted >= 90,
            "the scan found only {counted} paths; it is reading the wrong text"
        );
    }

    /// rustfmt wraps a long dispatch arm onto the next line. The scan still has to see it.
    #[test]
    fn a_dispatch_arm_rustfmt_wrapped_is_still_read() {
        let poteto = scan()
            .into_iter()
            .find(|scanned| scanned.file == "poteto.rs")
            .expect("poteto.rs is scanned");
        let found = poteto.served.iter().any(|(paths, function)| {
            function == "cmd_hypothesis"
                && paths.iter().any(|path| path == "hypothesis list")
                && paths.iter().any(|path| path == "hypothesis refute")
        });
        assert!(
            found,
            "poteto.rs dispatches hypothesis, but the scan did not read the wrapped arm: {:?}",
            poteto.served
        );
    }

    /// Every option a command reads is one its grammar defines, by the name the Python gave it
    /// (`args.audience`, not the flag's own `--for`): a name the table does not have reads as "not
    /// given" every time, and nothing else says so. Read from the files as text, because what a
    /// command reads is decided when it is written. A helper that takes the arguments is judged by
    /// the commands that call it.
    #[test]
    fn every_option_a_command_reads_is_one_its_grammar_defines() {
        use fancy_regex::Regex;
        let starts = Regex::new(r"(?m)^(?:pub(?:\(crate\))? )?fn (\w+)\(([^\n]*)").unwrap();
        let reads =
            Regex::new(r#"args\.(?:opt|flag|list|number|given)\("([A-Za-z0-9_]+)"\)"#).unwrap();
        let mut checked = 0;
        let mut problems: Vec<String> = Vec::new();
        for scanned in scan() {
            let text = scanned.text;
            let file = scanned.file;
            // Every function: where its body starts, its name, and whether it takes the arguments.
            let mut opens: Vec<(usize, String, bool)> = Vec::new();
            for found in starts.captures_iter(text).flatten() {
                let whole = found.get(0).expect("a whole match");
                let takes = found
                    .get(2)
                    .map_or(false, |line| line.as_str().contains("args: &Args"));
                opens.push((whole.start(), found[1].to_string(), takes));
            }
            let end_of = |at: usize| opens.get(at + 1).map_or(text.len(), |next| next.0);
            let read_in = |body: &str| -> Vec<String> {
                reads
                    .captures_iter(body)
                    .flatten()
                    .map(|found| found[1].to_string())
                    .collect()
            };
            let read: Vec<Vec<String>> = (0..opens.len())
                .map(|at| read_in(&text[opens[at].0..end_of(at)]))
                .collect();
            // Which commands call each helper that takes the arguments.
            let mut callers: Vec<Vec<usize>> = vec![Vec::new(); opens.len()];
            for helper in 0..opens.len() {
                let takes = opens[helper].2;
                if !takes || opens[helper].1.starts_with("cmd_") {
                    continue;
                }
                for command in 0..opens.len() {
                    let called = opens[command].1.starts_with("cmd_")
                        && text[opens[command].0..end_of(command)]
                            .contains(&format!(" {}(", opens[helper].1));
                    if called {
                        callers[helper].push(command);
                    }
                }
            }
            for (paths, function) in &scanned.served {
                let Some(at) = opens.iter().position(|(_, name, _)| name == function) else {
                    problems.push(format!(
                        "{file}: dispatch names {function}, which is not there"
                    ));
                    continue;
                };
                let shown = paths.join(" | ");
                let mut names: Vec<&'static str> = Vec::new();
                for path in paths {
                    match crate::cli::destinations(path) {
                        Some(found) => names.extend(found),
                        None => problems
                            .push(format!("{file}: {path} is served but not in the grammar")),
                    }
                }
                let has = |name: &str| names.iter().any(|known| *known == name);
                let mut judge = |helper: usize, through: Option<&str>| {
                    for name in &read[helper] {
                        checked += 1;
                        if !has(name) {
                            let how = match through {
                                None => format!("reads {name}"),
                                Some(helper) => format!("reaches {name} through {helper}"),
                            };
                            problems.push(format!(
                                "{file}: `{shown}` {how}, which its grammar does not have (it has {})",
                                names.join(", ")
                            ));
                        }
                    }
                };
                judge(at, None);
                for helper in 0..opens.len() {
                    if callers[helper].contains(&at) {
                        judge(helper, Some(&opens[helper].1));
                    }
                }
            }
        }
        assert!(
            checked >= 170,
            "the scan found only {checked} reads; it is looking at the wrong text"
        );
        assert!(problems.is_empty(), "\n{}", problems.join("\n"));
    }

    #[test]
    fn what_say_prints_is_seen_by_a_test_and_by_the_terminal() {
        let (cell, _held) = capture();
        say("first");
        say("");
        say("third");
        assert_eq!(cell.borrow().lines(), ["first", "", "third"]);
        assert_eq!(cell.borrow().text(), "first\n\nthird");
        drop(_held);
        say("this one goes to stdout, where nothing checks it");
    }

    #[test]
    fn a_delegated_session_is_not_the_human_whatever_terminal_it_has() {
        let mut home = Home::new("commands-human-");
        plain(&mut home);
        home.set_more("HARNESS_DELEGATED", "1");
        let error = human("Approving").unwrap_err();
        assert_eq!(error.exit_code, util::EXIT_DENY);
        assert_eq!(
            error.message,
            "Approving is the human's decision; an agent session cannot make it"
        );
        let error = not_an_agent("Editing the policy").unwrap_err();
        assert_eq!(
            error.message,
            "Editing the policy is the human's to do, in a terminal of their own (this is a delegated \
             or driven session)."
        );
    }

    #[test]
    fn without_a_terminal_of_their_own_nobody_approves_and_a_listed_bridge_speaks() {
        let mut home = Home::new("commands-channel-");
        plain(&mut home);
        let error = human("Approving").unwrap_err();
        assert_eq!(error.exit_code, util::EXIT_DENY);
        assert!(
            error.message.starts_with(
                "Approving is the human's decision: run it in your own terminal ("
            ) && error.message.ends_with(
                "). In a chat, send `approve <request id>` or `deny <request id>` as a message of \
                 its own instead."
            ),
            "{}",
            error.message
        );
        assert!(not_an_agent("Rewriting this engineer's settings").is_ok());

        home.set_more("HARNESS_HUMAN_CHANNEL", "test");
        std::fs::create_dir_all(home.engineer()).unwrap();
        std::fs::write(
            home.engineer().join("engineer.toml"),
            "[auth]\nchannels = [\"test\"]\n",
        )
        .unwrap();
        crate::config::forget();
        auth::forget();
        assert_eq!(human("Approving").unwrap(), "channel:test");
        home.set_more("HARNESS_HUMAN_CHANNEL", "whatever-i-like");
        assert!(
            human("Approving").is_err(),
            "a name nobody registered is nobody"
        );
    }
}
