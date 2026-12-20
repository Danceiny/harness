//! The evolution loop on the command line (M11): `harness evolve list|order|replay|settle|keep|
//! revert`. Harness perceives from the record and measures; the agent phrases the check; the human
//! decides what is kept. Nothing is adopted on an opinion ([`crate::evolve`]).
//!
//! - `list` shows what the records propose, each by its id.
//! - `order <id>` prints the work order that has the agent phrase the check.
//! - `replay <id>` measures a check on the trees of two recorded runs; `settle <id>` measures a
//!   hand fix's step on this machine. Both only measure.
//! - `keep <id>` measures again, asks the human as an owner decision, and writes what is verified
//!   where it lives — a step in the tool, or a Definition-of-Done item in the contract.
//! - `revert <id>` puts a check down for good: journaled, and not proposed again for that evidence.
use serde_json::Value;

use crate::auth;
use crate::bail;
use crate::cli::Args;
use crate::commands::{project, say, EXIT_NOT_DONE, EXIT_OK};
use crate::contract;
use crate::evolve::{self, Candidate, Kind, Measurement};
use crate::tasks;
use crate::util::{self, Result};

/// The scenario a kept check is asked under, and the scope it is asked at: one per project.
const KEEP_RULE: &str = "evolve:keep";

fn session() -> String {
    std::env::var("HARNESS_SESSION").unwrap_or_default()
}

/// The candidate a command names: by its id, or by enough of one to be unambiguous.
fn candidate_named(wanted: &str) -> Result<Candidate> {
    let wanted = wanted.trim().trim_start_matches("V-").to_lowercase();
    if wanted.is_empty() {
        bail!("name the candidate: `harness evolve list` shows each with its id");
    }
    let found = evolve::candidates()?;
    let bare = |candidate: &Candidate| {
        candidate
            .id()
            .trim_start_matches("V-")
            .to_lowercase()
    };
    if let Some(exact) = found.iter().find(|candidate| bare(candidate) == wanted) {
        return Ok(exact.clone());
    }
    let matches: Vec<&Candidate> = found
        .iter()
        .filter(|candidate| bare(candidate).starts_with(&wanted))
        .collect();
    match matches.len() {
        1 => Ok(matches[0].clone()),
        0 => bail!(
            "no candidate {} (`harness evolve list` shows what does)",
            wanted
        ),
        _ => bail!(
            "{} names more than one candidate: {}",
            wanted,
            matches
                .iter()
                .map(|candidate| candidate.id())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// What a candidate is, in the words of `list`.
fn described(candidate: &Candidate) -> String {
    match candidate.kind {
        Kind::HandFix => format!(
            "the same command failed as {} and passed as {} on one commit ({})",
            candidate.evidence.first().map(String::as_str).unwrap_or("?"),
            candidate.evidence.get(1).map(String::as_str).unwrap_or("?"),
            candidate.times.first().map(String::as_str).unwrap_or("?")
        ),
        Kind::Stall => format!(
            "the stop gate stalled {}× against: {}",
            candidate.times.len(),
            candidate.evidence.first().map(String::as_str).unwrap_or("?")
        ),
        Kind::Correction => format!(
            "the human had to say it {}×: {}",
            candidate.evidence.len(),
            candidate.evidence.join(", ")
        ),
        Kind::Claim => format!(
            "an outcome was claimed with no run behind it ({})",
            candidate.times.first().map(String::as_str).unwrap_or("?")
        ),
    }
}

/// What a command was given to measure with: the fix and the check that says when it is done (a
/// hand fix, on this machine), or a check and the runs whose trees it is measured on.
enum Given {
    Settle { run: String, check: String },
    Replay {
        check: String,
        bad: String,
        good: String,
        quiet: Vec<String>,
    },
}

impl Given {
    /// The command that is being judged.
    fn check(&self) -> &str {
        match self {
            Given::Settle { check, .. } | Given::Replay { check, .. } => check,
        }
    }
}

fn given(args: &Args, candidate: &Candidate) -> Result<Given> {
    let run = args.opt("run").to_string();
    let check = args.opt("check").to_string();
    if candidate.kind == Kind::HandFix {
        // A hand fix is the same tree twice: the two runs share a commit, so only the machine can
        // show what the fix does.
        if run.is_empty() || check.is_empty() {
            bail!(
                "a hand fix is measured on this machine, not on trees — its two runs share a commit. \
                 Name the fix and the check that says when it is done: `harness evolve <action> {} \
                 --run \"<the fix>\" --check \"<true when done>\"`",
                candidate.id()
            );
        }
        return Ok(Given::Settle { run, check });
    }
    if check.is_empty() {
        bail!(
            "name the candidate check: `harness evolve <action> {} --check \"<command>\"`",
            candidate.id()
        );
    }
    let mut bad = args.opt("bad").to_string();
    let mut good = args.opt("good").to_string();
    if bad.is_empty() && good.is_empty() && candidate.evidence.len() == 2 {
        bad = candidate.evidence[0].clone();
        good = candidate.evidence[1].clone();
    }
    if bad.is_empty() || good.is_empty() {
        bail!(
            "name the two runs whose trees the check must fail and pass on: --bad <run> --good \
             <run> (`harness evidence list`); `harness evolve replay {} --bad <run> --good <run>`",
            candidate.id()
        );
    }
    Ok(Given::Replay {
        check,
        bad,
        good,
        quiet: args.list("quiet"),
    })
}

fn measure(project: &crate::paths::Project, candidate: &Candidate, given: &Given) -> Result<Measurement> {
    match given {
        Given::Settle { run, check } => evolve::settle(&project.root, &candidate.task, run, check),
        Given::Replay {
            check,
            bad,
            good,
            quiet,
        } => evolve::replay(&project.root, check, bad, good, quiet),
    }
}

/// The run's role, as the journal spells it (`Role::word` is public but the match is local).
fn role_word(role: evolve::Role) -> &'static str {
    match role {
        evolve::Role::Bad => "bad",
        evolve::Role::Good => "good",
        evolve::Role::Quiet => "quiet",
        evolve::Role::CheckNow => "check-now",
        evolve::Role::Fix => "fix",
        evolve::Role::CheckAgain => "check-again",
        evolve::Role::FixAgain => "fix-again",
    }
}

/// One line per run — its role, the tree it ran on, how it came out, and the run that recorded it
/// — then the verdict. Whether the measurement verified the check.
fn report_measurement(measurement: &Measurement) -> bool {
    for run in &measurement.runs {
        let on = if run.from.is_empty() {
            "this machine".to_string()
        } else {
            format!("tree {}", run.from)
        };
        let commit = if run.commit.is_empty() {
            "-".to_string()
        } else {
            util::truncate(&run.commit, 12)
        };
        if run.problem.is_empty() {
            say(&format!(
                "{:<11} {:<33} @{:<12} exit={}  (run {})",
                role_word(run.role),
                on,
                commit,
                run.exit_code,
                run.evidence
            ));
        } else {
            say(&format!(
                "{:<11} {:<33} @{:<12} not run ({})",
                role_word(run.role),
                on,
                commit,
                run.problem
            ));
        }
    }
    if measurement.verified() {
        say("Verified: it came out as asked on every run.");
        true
    } else {
        say("Not verified: nothing is kept for a check that did not come out as asked on every run.");
        false
    }
}

/// What is said while a request waits, as every scenario's is.
fn approval_help(request: &Value) {
    let id = request
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    say(&format!(
        "Waiting for the human: {} [{}] {}/{} — {}",
        id,
        request
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        request
            .get("scenario")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        request
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        util::one_line(
            request
                .get("what")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            90
        )
    ));
    say(&format!(
        "  approve: they send `approve {id}` as a message of its own in the chat, or run `harness \
         auth approve {id}` in a terminal"
    ));
    say("  then run the same command again; until then continue with work that does not need it");
    say(&format!(
        "  `harness auth wait {id} --timeout 15m` blocks until they answer"
    ));
}

pub fn cmd_evolve_list(args: &Args) -> Result<i32> {
    let wanted = args.opt("kind");
    let mut shown = 0;
    for candidate in evolve::candidates()? {
        if !wanted.is_empty() && candidate.kind.word() != wanted {
            continue;
        }
        shown += 1;
        say(&format!(
            "{} {:<10} {:<24} {}",
            candidate.id(),
            candidate.kind.word(),
            if candidate.task.is_empty() {
                "-"
            } else {
                &candidate.task
            },
            described(&candidate)
        ));
    }
    if shown == 0 {
        say("Nothing proposes itself: no hand fix, stall, correction or sent-back claim in the records.");
        return Ok(EXIT_OK);
    }
    say("");
    say("Next: `harness evolve order <id>` prints the work order that has the agent phrase the check. Then `harness evolve replay <id> --check \"<command>\" --bad <run> --good <run>` measures it — for a hand fix, `harness evolve settle <id> --run \"<the fix>\" --check \"<true when done>\"`. `keep` asks the human and writes what is verified; `revert` puts a check down.");
    Ok(EXIT_OK)
}

pub fn cmd_evolve_order(args: &Args) -> Result<i32> {
    let candidate = candidate_named(&args.first(""))?;
    say(&evolve::proposal_task(&candidate));
    Ok(EXIT_OK)
}

/// Measure and report; nothing is written. Exit 0 when the check is verified, 2 when it is not.
fn only_measure(args: &Args, candidate: &Candidate) -> Result<i32> {
    let given = given(args, candidate)?;
    let project = project()?;
    let verified = report_measurement(&measure(&project, candidate, &given)?);
    Ok(if verified { EXIT_OK } else { EXIT_NOT_DONE })
}

pub fn cmd_evolve_replay(args: &Args) -> Result<i32> {
    let candidate = candidate_named(&args.first(""))?;
    if candidate.kind == Kind::HandFix {
        bail!(
            "{} is a hand-fix: its two runs share a commit, so it is measured on this machine — \
             `harness evolve settle {} --run \"<the fix>\" --check \"<true when done>\"`",
            candidate.id(),
            candidate.id()
        );
    }
    only_measure(args, &candidate)
}

pub fn cmd_evolve_settle(args: &Args) -> Result<i32> {
    let candidate = candidate_named(&args.first(""))?;
    if candidate.kind != Kind::HandFix {
        bail!(
            "{} is a {}: its check is measured on the trees of two recorded runs — `harness evolve \
             replay {} --check \"<command>\" --bad <run> --good <run>`",
            candidate.id(),
            candidate.kind.word(),
            candidate.id()
        );
    }
    only_measure(args, &candidate)
}

pub fn cmd_evolve_keep(args: &Args) -> Result<i32> {
    let project = project()?;
    let candidate = candidate_named(&args.first(""))?;
    let given = given(args, &candidate)?;
    let measurement = measure(&project, &candidate, &given)?;
    if !report_measurement(&measurement) {
        return Ok(EXIT_NOT_DONE);
    }
    let check = given.check().to_string();
    // The task is what a hand fix is learned against; anything else keeps to the contract.
    let mut task = if candidate.task.is_empty() {
        tasks::Task::default()
    } else {
        tasks::load(&candidate.task)?
    };
    // Economics: do not grow the harness while asks are stale or attention is over budget;
    // with --baseline, also refuse reward-indicator regression vs the snapshot.
    let current = crate::economics::gate_task_for_keep(&task)?;
    if let Some(path) = args.given("baseline").filter(|path| !path.is_empty()) {
        let baseline = crate::economics::load_score(std::path::Path::new(path))?;
        let delta = crate::economics::gate_keep(&baseline, &current)?;
        say(&format!(
            "Economics: keep allowed (R {}/4 → {}/4).",
            delta.before_passed, delta.after_passed
        ));
    }
    // Skill-kind routing (craft / stack / domain / site). Domain/stack packs are announced;
    // dumping them into craft playbooks is refused. Auto pack writers come later.
    if let Some(raw_kind) = args.given("kind").filter(|kind| !kind.is_empty()) {
        let kind = crate::levels::SkillKind::parse(raw_kind)?;
        let stack = args.given("stack").unwrap_or("");
        let domain = args.given("domain").unwrap_or("");
        let scope = args.given("scope").unwrap_or("");
        let target = crate::levels::route_keep(kind, stack, domain, scope)?;
        let destination = match &target {
            crate::levels::KeepTarget::CraftPlaybook => {
                "craft playbook / org craft pack".to_string()
            }
            crate::levels::KeepTarget::StackPack { stack } => format!("stack pack `{stack}`"),
            crate::levels::KeepTarget::DomainPack { domain, scope } => {
                format!("domain pack `{domain}` (scope={scope})")
            }
            crate::levels::KeepTarget::SiteTool => {
                "site tool (repository `.harness/tools`)".to_string()
            }
        };
        say(&format!(
            "Skill kind: {kind} → {destination} (docs/skills-and-levels.md; ladder through P9)."
        ));
        match target {
            crate::levels::KeepTarget::DomainPack { .. }
            | crate::levels::KeepTarget::StackPack { .. } => {
                bail!(
                    "keep verified the check, but a {kind} lesson must land in {destination} — \
                     refuse writing it into craft playbooks or an unlabeled tool step; copy the \
                     lesson into that pack (pack auto-writers are not in this release)"
                );
            }
            crate::levels::KeepTarget::CraftPlaybook | crate::levels::KeepTarget::SiteTool => {}
        }
    }
    let lives = if candidate.kind == Kind::HandFix {
        "a step of the repository's tool".to_string()
    } else {
        "a Definition-of-Done item of the repository's contract".to_string()
    };
    let (request, status) = auth::file_request(
        Some(&project),
        contract::SCENARIO,
        &format!("evolve@{}", project.id()),
        &util::one_line(
            &format!("Keep the check `{check}` as {lives} — {}", described(&candidate)),
            300,
        ),
        &check,
        KEEP_RULE,
        "declared",
        &candidate.task,
        &session(),
        "",
        "",
        "",
    )?;
    if status == "pending" {
        approval_help(&request);
        return Ok(auth::EXIT_ASK);
    }
    let kept = evolve::keep(&mut task, &project.root, &candidate, &check, &measurement)?;
    match kept {
        evolve::kept::What::ToolStep(name) => {
            say(&format!(
                "Kept as the tool step `{name}` in {}: the scripts and skills are written again — \
                 commit them with your change.",
                crate::tools::MANIFEST
            ));
        }
        evolve::kept::What::ContractItem(item) => {
            say(&format!(
                "Kept as the Definition-of-Done item `{item}` in {} — commit the contract so every \
                 engineer here runs the check.",
                project.relative(&project.config_path())
            ));
        }
    }
    Ok(EXIT_OK)
}

pub fn cmd_evolve_revert(args: &Args) -> Result<i32> {
    let candidate = candidate_named(&args.first(""))?;
    let check = args.opt("check").to_string();
    let measurement = if check.is_empty() {
        // Put down without a measurement: the journal says that is what happened.
        Measurement { runs: Vec::new() }
    } else {
        let given = given(args, &candidate)?;
        measure(&project()?, &candidate, &given)?
    };
    evolve::revert(&candidate, &check, &measurement)?;
    say(&format!(
        "Reverted {} ({}): it is not proposed again for that evidence.",
        candidate.id(),
        candidate.kind.word()
    ));
    Ok(EXIT_OK)
}

/// The commands of this file, by the path typed on the command line; `None` when it is another
/// file's.
pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "evolve list" => cmd_evolve_list,
        "evolve order" => cmd_evolve_order,
        "evolve replay" => cmd_evolve_replay,
        "evolve settle" => cmd_evolve_settle,
        "evolve keep" => cmd_evolve_keep,
        "evolve revert" => cmd_evolve_revert,
        _ => return None,
    };
    Some(run(args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::gates::{cmd_auth_approve, cmd_bootstrap};
    use crate::commands::{capture, Capture};
    use crate::evidence::{self, CommandSpec, Evidence};
    use crate::journal;
    use crate::paths::{self, Project};
    use crate::testutil::{self, Home};

    /// A scratch machine whose one engineer answers on the `test` bridge, a repository adopted as
    /// `demo`, and a task.
    struct World {
        home: Home,
        repo: std::path::PathBuf,
        project: Project,
        task: tasks::Task,
    }

    impl World {
        fn new(prefix: &str) -> Self {
            let mut home = Home::new(prefix);
            for marker in auth::AGENT_MARKERS {
                home.set_more(marker, "");
            }
            for name in [
                "HARNESS_PROJECT",
                "HARNESS_SESSION",
                "HARNESS_DELEGATED",
                "HARNESS_DRIVEN",
                "HARNESS_HUMAN_CHANNEL",
            ] {
                home.set_more(name, "");
            }
            home.set_more("GIT_CONFIG_NOSYSTEM", "1");
            home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
            home.set_more("GIT_TERMINAL_PROMPT", "0");
            let repo = home.dir.path().join("repo");
            testutil::repository(&repo);
            std::fs::create_dir_all(repo.join(".harness")).unwrap();
            std::fs::write(
                repo.join(".harness/project.toml"),
                "[project]\nid = \"demo\"\n",
            )
            .unwrap();
            std::fs::create_dir_all(paths::home()).unwrap();
            std::fs::write(
                paths::engineer_config(),
                "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\nrole = \"backend engineer\"\n\n[auth]\nchannels \
                 = [\"test\"]\n",
            )
            .unwrap();
            crate::config::forget();
            auth::forget();
            let project = Project::new(&repo);
            let task = tasks::create(
                &repo,
                None,
                "Ship the filter",
                "",
                "",
                None,
                true,
                &[],
                &[],
                &[],
                None,
            )
            .unwrap();
            Self {
                home,
                repo,
                project,
                task,
            }
        }

        /// One recorded run of `command` for the task.
        fn prove(&self, command: &str) -> Evidence {
            evidence::run_recorded(
                &self.project,
                &CommandSpec::Shell(command.to_string()),
                "",
                &self.task.id,
                None,
                &[],
                false,
                None,
            )
            .unwrap()
        }

        fn commit(&self, message: &str) {
            testutil::git(&self.repo, &["git", "add", "-A"]);
            testutil::git(
                &self.repo,
                &[
                    "git",
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@example.invalid",
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    message,
                ],
            );
        }

        /// The human speaks on the test bridge.
        fn human(&mut self) {
            self.home.set_more("HARNESS_HUMAN_CHANNEL", "test");
        }

        /// Run a command in the repository, holding what it printed.
        fn run_in<T>(&self, run: impl FnOnce() -> T) -> (T, Capture) {
            let old = std::env::current_dir().unwrap();
            std::env::set_current_dir(&self.repo).unwrap();
            let (cell, held) = capture();
            let outcome = run();
            std::env::set_current_dir(&old).unwrap();
            drop(held);
            (outcome, cell)
        }
    }

    fn args(path: &str, values: &[(&str, Value)], positionals: &[&str]) -> Args {
        Args {
            path: path.to_string(),
            values: values
                .iter()
                .map(|(key, value)| (key.to_string(), value.clone()))
                .collect(),
            positionals: positionals.iter().map(|p| p.to_string()).collect(),
        }
    }

    fn text(value: &str) -> Value {
        Value::String(value.to_string())
    }

    fn out_of(cell: &Capture) -> String {
        cell.borrow().lines().join("\n")
    }

    /// The request a kept check is waiting for, read off the line that says so.
    fn waiting_for(out: &str) -> String {
        out.lines()
            .find(|line| line.starts_with("Waiting for the human: "))
            .unwrap_or_else(|| panic!("no request is waiting:\n{out}"))
            .trim_start_matches("Waiting for the human: ")
            .split(' ')
            .next()
            .unwrap()
            .to_string()
    }

    #[test]
    fn nothing_proposes_itself() {
        let world = World::new("cmd-evolve-empty-");
        let (result, cell) = world.run_in(|| cmd_evolve_list(&args("evolve list", &[], &[])));
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out_of(&cell),
            "Nothing proposes itself: no hand fix, stall, correction or sent-back claim in the records."
        );
    }

    #[test]
    fn a_hand_fix_is_listed_ordered_settled_and_kept_as_a_tool_step() {
        let mut world = World::new("cmd-evolve-hand-");
        let failed = world.prove("test -f ready");
        assert_ne!(failed.exit_code, 0);
        std::fs::write(world.repo.join("ready"), "").unwrap();
        let passed = world.prove("test -f ready");
        assert_eq!(passed.exit_code, 0);

        let (result, cell) = world.run_in(|| cmd_evolve_list(&args("evolve list", &[], &[])));
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        let line = out.lines().next().unwrap();
        assert!(
            line.contains(&format!(" {:<10} {} ", "hand-fix", world.task.id)),
            "{line}"
        );
        assert!(
            line.contains(&format!(
                "{} the same command failed as {} and passed as {} on one commit (",
                world.task.id,
                failed.id,
                passed.id
            )),
            "{line}"
        );
        let id = line.split(' ').next().unwrap().to_string();
        assert!(out.contains("harness evolve order <id>"), "{out}");

        let (result, cell) = world.run_in(|| {
            cmd_evolve_order(&args("evolve order", &[], &[&id]))
        });
        let order = out_of(&cell);
        assert_eq!(result.unwrap(), 0);
        assert!(
            order.starts_with(&format!(
                "[harness] EVOLVE PROPOSAL — task {}. ",
                world.task.id
            )),
            "{order}"
        );
        assert!(order.contains("Write the fix as one tool step"), "{order}");

        // The wrong verb for the kind says which one is right.
        let (result, _cell) = world.run_in(|| {
            cmd_evolve_replay(&args(
                "evolve replay",
                &[("check", text("true")), ("bad", text("x")), ("good", text("y"))],
                &[&id],
            ))
        });
        assert!(
            result.unwrap_err().message.contains("harness evolve settle"),
            "{}",
            id
        );
        // An id nobody has.
        let (result, _cell) = world.run_in(|| {
            cmd_evolve_order(&args("evolve order", &[], &["V-ffffffff"]))
        });
        assert!(
            result
                .unwrap_err()
                .message
                .starts_with("no candidate ffffffff"),
            "{}",
            id
        );

        // Measured on this machine: a check that cannot say "done" of the fixed machine is wrong.
        let (result, cell) = world.run_in(|| {
            cmd_evolve_settle(&args(
                "evolve settle",
                &[("run", text("true")), ("check", text("test -f missing"))],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), EXIT_NOT_DONE, "{out}");
        assert!(
            out.starts_with(&format!("{:<11} this machine", "check-now")),
            "{out}"
        );
        assert!(out.ends_with("Not verified: nothing is kept for a check that did not come out as asked on every run."), "{out}");

        let (result, cell) = world.run_in(|| {
            cmd_evolve_settle(&args(
                "evolve settle",
                &[("run", text("true")), ("check", text("test -f ready"))],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        let roles: Vec<&str> = out
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .collect();
        assert_eq!(roles, ["check-now", "fix", "check-again", "fix-again", "Verified:"], "{out}");
        let entries = evidence::entries(&world.project, 50, &world.task.id);
        assert_eq!(entries.len(), 2 + 4 + 1, "the settle runs are recorded: {entries:?}");

        // Nothing is kept without the human's word.
        let (result, cell) = world.run_in(|| {
            cmd_bootstrap(&args("bootstrap", &[("write", Value::Bool(true))], &[]))
        });
        assert_eq!(result.unwrap(), 0, "{}", out_of(&cell));
        let (result, cell) = world.run_in(|| {
            cmd_evolve_keep(&args(
                "evolve keep",
                &[("run", text("true")), ("check", text("test -f ready"))],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), auth::EXIT_ASK, "{out}");
        let request = waiting_for(&out);
        assert!(
            out.contains(&format!("owner-decision/evolve@demo")),
            "{out}"
        );
        let manifest = std::fs::read_to_string(world.repo.join(crate::tools::MANIFEST)).unwrap();
        assert!(!manifest.contains("learn-1"), "{manifest}");

        // The human approves once; the same command keeps it.
        world.human();
        let (result, cell) = world.run_in(|| {
            cmd_auth_approve(&args(
                "auth approve",
                &[("once", Value::Bool(true))],
                &[&request],
            ))
        });
        assert_eq!(result.unwrap(), 0, "{}", out_of(&cell));
        let (result, cell) = world.run_in(|| {
            cmd_evolve_keep(&args(
                "evolve keep",
                &[("run", text("true")), ("check", text("test -f ready"))],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(
            out.ends_with(&format!(
                "Kept as the tool step `learn-1` in {}: the scripts and skills are written again — \
                 commit them with your change.",
                crate::tools::MANIFEST
            )),
            "{out}"
        );
        let manifest = std::fs::read_to_string(world.repo.join(crate::tools::MANIFEST)).unwrap();
        assert!(manifest.contains("name = \"learn-1\""), "{manifest}");
        assert!(manifest.contains(&format!("learned_from = [\"{}\", \"{}\"]", failed.id, passed.id)), "{manifest}");
        assert!(
            journal::tail(50, &["evolve.keep"], "").len() == 1,
            "what was kept is journaled with its measurement"
        );
    }

    #[test]
    fn a_claim_is_replayed_on_two_trees_kept_to_the_contract_or_reverted() {
        let mut world = World::new("cmd-evolve-claim-");
        world.commit("without the feature");
        let bad = world.prove("test -f feat");
        assert_ne!(bad.exit_code, 0);
        std::fs::write(world.repo.join("feat"), "").unwrap();
        world.commit("with the feature");
        let good = world.prove("test -f feat");
        assert_eq!(good.exit_code, 0);
        journal::log(
            "claims.unsupported",
            Some(&world.project),
            vec![
                ("task", Value::String(world.task.id.clone())),
                ("count", Value::from(2)),
            ],
        );

        let (result, cell) = world.run_in(|| cmd_evolve_list(&args("evolve list", &[], &[])));
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        let line = out.lines().next().unwrap().to_string();
        assert!(
            line.contains(&format!(" {:<10} ", "claim"))
                && line.contains("an outcome was claimed with no run behind it"),
            "{line}"
        );
        let id = line.split(' ').next().unwrap().to_string();

        let (result, _cell) = world.run_in(|| {
            cmd_evolve_replay(&args("evolve replay", &[("check", text("test -f feat"))], &[&id]))
        });
        assert!(
            result
                .unwrap_err()
                .message
                .starts_with("name the two runs whose trees the check must fail and pass on"),
            "{id}"
        );

        // Swapped runs: the check passes where it had to fail.
        let (result, cell) = world.run_in(|| {
            cmd_evolve_replay(&args(
                "evolve replay",
                &[
                    ("check", text("test -f feat")),
                    ("bad", text(&good.id)),
                    ("good", text(&bad.id)),
                ],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), EXIT_NOT_DONE, "{out}");
        assert!(
            out.starts_with(&format!("{:<11} tree {}", "bad", good.id)),
            "the tree named --bad is the one that had passed: {out}"
        );

        let (result, cell) = world.run_in(|| {
            cmd_evolve_replay(&args(
                "evolve replay",
                &[
                    ("check", text("test -f feat")),
                    ("bad", text(&bad.id)),
                    ("good", text(&good.id)),
                    ("quiet", text(&good.id)),
                ],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(out.ends_with("Verified: it came out as asked on every run."), "{out}");
        assert!(
            out.contains(&format!("\n{:<11} tree {}", "quiet", good.id)),
            "{out}"
        );

        // Kept to the contract on the human's word.
        let (result, cell) = world.run_in(|| {
            cmd_evolve_keep(&args(
                "evolve keep",
                &[
                    ("check", text("test -f feat")),
                    ("bad", text(&bad.id)),
                    ("good", text(&good.id)),
                ],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), auth::EXIT_ASK, "{out}");
        let request = waiting_for(&out);
        world.human();
        world.run_in(|| {
            cmd_auth_approve(&args("auth approve", &[], &[&request]))
        })
        .0
        .unwrap();
        let (result, cell) = world.run_in(|| {
            cmd_evolve_keep(&args(
                "evolve keep",
                &[
                    ("check", text("test -f feat")),
                    ("bad", text(&bad.id)),
                    ("good", text(&good.id)),
                ],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(
            out.ends_with(&format!(
                "Kept as the Definition-of-Done item `{}` in .harness/project.toml — commit the contract \
                 so every engineer here runs the check.",
                journal::tail(50, &["evolve.keep"], "")
                    .first()
                    .and_then(|record| record.get("item"))
                    .and_then(Value::as_str)
                    .unwrap_or("?")
            )),
            "{out}"
        );
        let contract = std::fs::read_to_string(world.repo.join(".harness/project.toml")).unwrap();
        assert!(contract.contains("run = \"test -f feat\""), "{contract}");
    }

    #[test]
    fn a_reverted_check_is_not_proposed_again() {
        let world = World::new("cmd-evolve-revert-");
        let failed = world.prove("test -f ready");
        std::fs::write(world.repo.join("ready"), "").unwrap();
        let passed = world.prove("test -f ready");
        let (result, cell) = world.run_in(|| cmd_evolve_list(&args("evolve list", &[], &[])));
        assert_eq!(result.unwrap(), 0);
        let id = out_of(&cell).split(' ').next().unwrap().to_string();

        let (result, cell) = world.run_in(|| {
            cmd_evolve_revert(&args(
                "evolve revert",
                &[("run", text("false")), ("check", text("true"))],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(
            out.ends_with(&format!(
                "Reverted {} (hand-fix): it is not proposed again for that evidence.",
                id
            )),
            "{out}"
        );
        let (result, cell) = world.run_in(|| cmd_evolve_list(&args("evolve list", &[], &[])));
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out_of(&cell),
            "Nothing proposes itself: no hand fix, stall, correction or sent-back claim in the records."
        );
        assert_eq!((failed.exit_code, passed.exit_code), (1, 0));
    }
}
