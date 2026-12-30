//! What a client that harness starts is given of the Claude Code session around it, through the real binary. The
//! client is a stand-in that writes down the names of the variables it got: names, never a value. So is the check of a
//! lane's task, for what the lane's own process has.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const HARNESS: &str = env!("CARGO_BIN_EXE_harness");

/// What a command run in one session of the desktop app inherited of that session and of the app, on 2026-12-29 (app
/// 20.3155.2 for macOS, Claude Code 2.1.358). With [`PERSON`] it is every name of Claude Code's that was there.
const SESSION: &str = "\
    AI_AGENT CLAUDECODE CLAUDE_AGENT_SDK_VERSION CLAUDE_CODE_ACCOUNT_UUID CLAUDE_CODE_CHILD_NOTES_DIR \
    CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_DESKTOP_APP_VERSION CLAUDE_CODE_EAGER_FLUSH CLAUDE_CODE_EFFORT_LEVEL \
    CLAUDE_CODE_EMIT_TOOL_USE_SUMMARIES CLAUDE_CODE_ENABLE_ASK_USER_QUESTION_TOOL \
    CLAUDE_CODE_ENTRYPOINT CLAUDE_CODE_EXECPATH \
    CLAUDE_CODE_HOST_SESSION_ID CLAUDE_CODE_HOST_SHORT_SCRATCHPAD CLAUDE_CODE_HOST_SHORT_TEMP_DIRS \
    CLAUDE_CODE_MESSAGING_SOCKET CLAUDE_CODE_MESSAGING_TOKEN CLAUDE_CODE_ORGANIZATION_UUID \
    CLAUDE_CODE_REPORT_FINDINGS CLAUDE_CODE_SDK_HAS_HOST_AUTH_REFRESH CLAUDE_CODE_SESSION_ATTENDED \
    CLAUDE_CODE_SESSION_ID CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS CLAUDE_CODE_TERMINAL_MCP_TOOLS \
    CLAUDE_CODE_USER_EMAIL CLAUDE_EFFORT CLAUDE_PID CLAUDE_PREVIEW_CLASSIFIER_FLOOR USE_LOCAL_OAUTH \
    USE_STAGING_OAUTH";

/// The same from other sessions: by the documentation of Claude Code, or by what its code and the app's say they set.
const OTHER_SESSIONS: &str = "\
    CLAUDE_CODE_APPEND_PROMPT_HEAD CLAUDE_CODE_ARTIFACT_SHARE CLAUDE_CODE_ASKED_BY_CODE_TAB \
    CLAUDE_CODE_AUTOUPDATER_DISABLED_BY_HOST CLAUDE_CODE_AWAIT_FIRST_MESSAGE CLAUDE_CODE_BLANK_LAUNCH_ENV \
    CLAUDE_CODE_BRIDGE_SESSION_ID CLAUDE_CODE_CLASSIFIER_SUMMARY CLAUDE_CODE_COORDINATOR_MODE \
    CLAUDE_CODE_COWORK_FRAME_ARTIFACTS CLAUDE_CODE_DIAGNOSTICS_FILE CLAUDE_CODE_DRAWS_OFFER_LINE \
    CLAUDE_CODE_EMIT_USER_PROMPT_SUBMIT_HOOK_EVENTS CLAUDE_CODE_ENABLE_APPEND_SUBAGENT_PROMPT \
    CLAUDE_CODE_ENABLE_BG_SHELL_PRESSURE_REAP CLAUDE_CODE_ENABLE_FUNCTION_HOOKS CLAUDE_CODE_ENTRYPOINT_ON_REQUESTS \
    CLAUDE_CODE_ENVIRONMENT_KIND CLAUDE_CODE_EVAL_ALLOW_ARTIFACT_PUBLISH CLAUDE_CODE_EVAL_ALLOW_FLAG_OVERRIDES \
    CLAUDE_CODE_EVAL_INTERVIEW_SESSION CLAUDE_CODE_EXIT_CAUSE_ON_STDERR CLAUDE_CODE_FIZZY_GROVE \
    CLAUDE_CODE_GROWTHBOOK_KICK_FROM_INIT CLAUDE_CODE_GROWTHBOOK_KICK_ON_WARM_CACHE CLAUDE_CODE_HARBOR_KITE \
    CLAUDE_CODE_HOST_AUTH_ENV_VAR CLAUDE_CODE_HOST_CREDS_FILE CLAUDE_CODE_INDEXED_SALAMANDER \
    CLAUDE_CODE_INLINE_TOOLS CLAUDE_CODE_IN_CLAUDES_TERMINAL CLAUDE_CODE_JOYFUL_DOVE CLAUDE_CODE_LANTERN_PRISM \
    CLAUDE_CODE_LAUNCHED_BY_SESSION_IDS CLAUDE_CODE_MARL_SORREL CLAUDE_CODE_MARL_SORREL_UNTIL \
    CLAUDE_CODE_MCP_APPS_HOST CLAUDE_CODE_MCP_APPS_NO_TOOL_ROUTE CLAUDE_CODE_MEMORY_SUBAGENT_APPEND \
    CLAUDE_CODE_NOTIFICATIONS_HOST CLAUDE_CODE_OVERLOADED_RETRY_MAX_WAIT_MS CLAUDE_CODE_PANE_FOLDER_HASH \
    CLAUDE_CODE_PLUGIN_ATTRIBUTION CLAUDE_CODE_PLUGIN_SOURCES CLAUDE_CODE_POLL_EVENT_DECLARATIONS \
    CLAUDE_CODE_POST_TURN_MEMORY CLAUDE_CODE_POST_TURN_MEMORY_CONFIG CLAUDE_CODE_POST_TURN_MEMORY_SYNC \
    CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST CLAUDE_CODE_PROXY_SET_AFTER_START CLAUDE_CODE_QUESTION_PREVIEW_FORMAT \
    CLAUDE_CODE_RATE_LIMIT_TIER CLAUDE_CODE_RELAUNCH_HOME_TRUST CLAUDE_CODE_RELAUNCH_TERMINAL_SIZE \
    CLAUDE_CODE_RESUME_REASON CLAUDE_CODE_RESUME_SOURCE_ALIVE CLAUDE_CODE_RESUME_TRANSCRIPT_PATH \
    CLAUDE_CODE_SESSIONS_OAUTH_TOKEN CLAUDE_CODE_SESSION_ACCESS_TOKEN CLAUDE_CODE_SIDE_CHAT \
    CLAUDE_CODE_SILENT_TURN_REMINDER_TEXT CLAUDE_CODE_SKILL_ATTRIBUTION CLAUDE_CODE_SKILL_PROPOSALS \
    CLAUDE_CODE_SORTED_OTTER CLAUDE_CODE_SPARE_DEFER_ALL_MCP CLAUDE_CODE_SPEND_TAGS CLAUDE_CODE_STREAM_EVENT_HOLD_MS \
    CLAUDE_CODE_SUBAGENT_PROMPT_SNAPSHOT CLAUDE_CODE_SUBSCRIPTION_TYPE CLAUDE_CODE_SYNC_SESSION_REFS \
    CLAUDE_CODE_TAGS CLAUDE_CODE_TMUX_PREFIX CLAUDE_CODE_TMUX_PREFIX_CONFLICTS CLAUDE_CODE_TMUX_SESSION \
    CLAUDE_CODE_UPFRONT_TOOLS CLAUDE_CODE_WAIT_FOR_MANAGED_PLUGINS CLAUDE_CODE_WEBFETCH_MCP_TOOL \
    CLAUDE_CODE_WORKER_EPOCH CLAUDE_HELPER_KEEPS_SENDER CLAUDE_JOB_DIR CLAUDE_LAUNCHER_CONTRACT \
    CLAUDE_LAUNCHER_OLDEST_VERSION CLAUDE_PROJECT_DIR CLAUDE_RELAUNCH_SESSION_ADD_DIRS SESSION_INGRESS_URL \
    SYSTEM_REMINDER_MEMORY_CONTEXT";

/// Names no release has: one that adds such a name must not bring the fault back.
const TO_COME: &str = "\
    CLAUDE_BG_NOT_YET CLAUDE_BRIDGE_NOT_YET CLAUDE_CHROME_NOT_YET CLAUDE_CODE_BRIDGE_NOT_YET \
    CLAUDE_CODE_CHILD_NOT_YET CLAUDE_CODE_DESKTOP_NOT_YET CLAUDE_CODE_GROWTHBOOK_NOT_YET CLAUDE_CODE_HOST_NOT_YET \
    CLAUDE_CODE_MCP_APPS_NOT_YET CLAUDE_CODE_MESSAGING_NOT_YET CLAUDE_CODE_POST_TURN_NOT_YET \
    CLAUDE_CODE_QUESTION_NOT_YET CLAUDE_CODE_RELAUNCH_NOT_YET CLAUDE_CODE_SDK_NOT_YET CLAUDE_CODE_SESSION_NOT_YET \
    CLAUDE_CODE_STARTER_NOT_YET CLAUDE_LAUNCHER_NOT_YET CLAUDE_SSH_NOT_YET";

/// What a person chose: the documentation gives these names to them. Up to `MCP_SERVER_CONNECTION_BATCH_SIZE` they were
/// in that session too, and the app had set some of them: a name does not say whose value it holds.
const PERSON: &str = "\
    ANTHROPIC_AUTH_TOKEN ANTHROPIC_BASE_URL ANTHROPIC_DEFAULT_FABLE_MODEL_NAME ANTHROPIC_DEFAULT_HAIKU_MODEL_NAME \
    ANTHROPIC_DEFAULT_OPUS_MODEL_NAME ANTHROPIC_DEFAULT_SONNET_MODEL_NAME API_TIMEOUT_MS \
    CLAUDE_AGENT_SDK_MCP_NO_PREFIX CLAUDE_CODE_DISABLE_CRON CLAUDE_CODE_DISABLE_TERMINAL_TITLE \
    CLAUDE_CODE_EMIT_STARTUP_TIMING CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING CLAUDE_CODE_SIMPLE \
    CLAUDE_CODE_STARTUP_FAILURE_RESULTS DISABLE_AUTOUPDATER ENABLE_TOOL_SEARCH MCP_CONNECTION_NONBLOCKING \
    MCP_SERVER_CONNECTION_BATCH_SIZE ANTHROPIC_API_KEY ANTHROPIC_CUSTOM_HEADERS ANTHROPIC_MODEL \
    CLAUDE_CODE_MAX_OUTPUT_TOKENS CLAUDE_CODE_OAUTH_TOKEN CLAUDE_CODE_PLUGIN_DIRS \
    CLAUDE_CODE_RESUME_INTERRUPTED_TURN CLAUDE_CODE_RESUME_PROMPT CLAUDE_CODE_SUBAGENT_MODEL \
    CLAUDE_CODE_TMUX_TRUECOLOR CLAUDE_CODE_USE_BEDROCK CLAUDE_CODE_USE_FOUNDRY CLAUDE_CODE_USE_VERTEX \
    CLAUDE_CONFIG_DIR CLAUDE_ENV_FILE MCP_TIMEOUT OTEL_RESOURCE_ATTRIBUTES";

/// Passed on whoever set it: what describes the endpoint in `ANTHROPIC_BASE_URL`, and what only ever forbids something.
const NEITHER: &str = "\
    CLAUDE_CODE_ENDPOINT_SERVES_WEB_SEARCH CLAUDE_CODE_MODEL_CAPABILITIES CLAUDE_CODE_MODEL_CATALOG \
    CLAUDE_CODE_MODEL_CATALOG_URL CLAUDE_CODE_USE_GATEWAY _CLAUDE_CODE_ASSUME_FIRST_PARTY_BASE_URL \
    CLAUDE_CODE_CHROME_MCP_ORG_DENIED CLAUDE_CODE_EVAL_ARTIFACT_STUB_DIR CLAUDE_CODE_EVAL_CONFINED \
    CLAUDE_CODE_FORCE_SANDBOX CLAUDE_CODE_OFF_PERSONS_MACHINE CLAUDE_CODE_SAFE_MODE \
    CLAUDE_CODE_SKIP_PLUGIN_MCP_SERVERS";

fn of_the_session() -> Vec<&'static str> {
    [SESSION, OTHER_SESSIONS, TO_COME]
        .iter()
        .flat_map(|names| names.split_whitespace())
        .collect()
}

fn of_the_person() -> Vec<&'static str> {
    [PERSON, NEITHER]
        .iter()
        .flat_map(|names| names.split_whitespace())
        .collect()
}

/// Writes the names down in a file called like itself.
const NAMES: &str =
    "#!/bin/sh\nawk 'BEGIN { for (name in ENVIRON) print name }' > \"$HOME/${0##*/}\"\n";

/// A stand-in for what Orca documents: a worktree git knows of, and a terminal the command is typed into. A terminal of
/// Orca's has the environment Orca was started with. Here that is a session's, the worst there is.
const ORCA: &str = r#"#!/bin/sh
case "$1 $2" in
  "worktree create") shift 5; cd "$HOME/repo" && git worktree add -q -b "me/$1" "$HOME/orca/$1" main ;;
  "terminal create")
    while [ "$1" != --command ]; do case "$1" in --worktree) tree=${2#*::} ;; esac; shift; done
    printf '%s' "$2" > "$HOME/typed"
    cd "$tree" && nohup sh -c "$2" >/dev/null 2>&1 & ;;
esac
"#;

struct World {
    dir: PathBuf,
}

impl World {
    fn new(name: &str) -> Self {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "harness-front-{name}-{}-{made}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("repo")).unwrap();
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let world = Self {
            dir: dir.canonicalize().unwrap(),
        };
        for program in ["client", "check"] {
            world.program(program, NAMES);
        }
        world.sh(&[], "git init -q -b main; git config user.email a@example.invalid; git config user.name t; \
             \"$HARNESS\" setup --name ada >/dev/null; \"$HARNESS\" init --verify true --id demo >/dev/null; \
             git add -A; git commit -q -m start");
        std::fs::write(
            world.dir.join("home/engineers/default/engineer.toml"),
            format!(
                "[engineer]\nid = \"ada\"\n\n[tiers.flash]\nagent = \"fake\"\nmodel = \"tiny\"\n\n[runners.fake]\n\
                 command = [\"{}/bin/client\", \"{{prompt}}\"]\n",
                world.dir.display()
            ),
        )
        .unwrap();
        world
    }

    fn program(&self, name: &str, text: &str) {
        let path = self.dir.join("bin").join(name);
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Run `script` in the repository with these variables set, and nothing of whoever runs the tests.
    fn sh(&self, variables: &[&str], script: &str) -> String {
        let path = format!(
            "{}/bin:{}",
            self.dir.display(),
            std::env::var("PATH").unwrap()
        );
        let out = Command::new("sh")
            .args(["-c", script])
            .current_dir(self.dir.join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .envs(
                variables
                    .iter()
                    .map(|name| (name, self.dir.join("made-up"))),
            )
            .env("PATH", path)
            .env("HOME", &self.dir)
            .env("HARNESS_HOME", self.dir.join("home"))
            .env("HARNESS", HARNESS)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{script}\n{said}");
        said
    }

    /// Run `script` as a command of a session of the desktop app.
    fn in_the_app(&self, script: &str) -> String {
        self.sh(
            &[vec!["HARNESS_SESSION"], of_the_session(), of_the_person()].concat(),
            script,
        )
    }

    /// The names of the variables `program` was given when it was last started.
    fn given(&self, program: &str) -> Vec<String> {
        let file = self.dir.join(program);
        let names = std::fs::read_to_string(&file).expect("it was started");
        std::fs::remove_file(file).unwrap();
        names.lines().map(str::to_string).collect()
    }
}

/// Hold a program to what it may have got in a session of the app.
fn nothing_of_the_session_and_all_of_the_person(given: &[String]) {
    let got = |name: &&str| given.iter().any(|one| one == name);
    let leaked: Vec<&str> = of_the_session().into_iter().filter(got).collect();
    let lost: Vec<&str> = of_the_person()
        .into_iter()
        .filter(|name| !got(name))
        .collect();
    assert_eq!(leaked, [""; 0], "of the session, {} names", leaked.len());
    assert_eq!(lost, [""; 0], "chosen by the person, and not passed on");
}

impl Drop for World {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

#[test]
fn a_client_gets_nothing_of_the_session_around_it_and_all_that_the_person_chose() {
    let world = World::new("client");
    world.in_the_app("\"$HARNESS\" task new 'Partial refund' --dod x && \"$HARNESS\" delegate coder 'Write the test'");
    let given = world.given("client");
    nothing_of_the_session_and_all_of_the_person(&given);
    for mark in ["HARNESS_DELEGATED", "HARNESS_ROLE", "HARNESS_SESSION"] {
        assert!(
            given.iter().any(|name| name == mark),
            "{mark} is not passed on"
        );
    }
    // Only `true` stands for a session in the cloud.
    world.in_the_app("CLAUDE_CODE_REMOTE=false \"$HARNESS\" drive --max-iterations 1; test $? = 2");
    nothing_of_the_session_and_all_of_the_person(&world.given("client"));

    // The level of effort outranks `--effort` in the command of a tier. No session's may reach a client; the one a
    // person exports in a terminal of their own must.
    world.sh(
        &["CLAUDE_CODE_EFFORT_LEVEL"],
        "\"$HARNESS\" delegate coder 'Write the other test'",
    );
    let given = world.given("client");
    assert!(given.iter().any(|name| name == "CLAUDE_CODE_EFFORT_LEVEL"));
}

/// In the cloud the whole machine is the session's: without its variables a client could not sign a commit, and would
/// take the session's id for its own.
#[test]
fn in_the_cloud_only_the_level_of_effort_is_held_back() {
    let world = World::new("cloud");
    world.in_the_app(
        "\"$HARNESS\" task new 'Partial refund' --dod x && \
         CLAUDE_CODE_REMOTE=true \"$HARNESS\" delegate coder 'Write the test'",
    );
    let given = world.given("client");
    let lost: Vec<&str> = [of_the_session(), of_the_person()]
        .concat()
        .into_iter()
        .filter(|name| !given.iter().any(|one| one == name))
        .collect();
    let held = ["CLAUDE_CODE_EFFORT_LEVEL"];
    assert_eq!(lost, held);
}

/// Orca types the command of a lane into a terminal, and one of macOS takes no line of more than 1024 bytes.
#[test]
fn nor_does_a_lane_in_the_background_or_in_a_terminal_of_orca() {
    let world = World::new("lane");
    world.program("orca", ORCA);
    // The checks of a task are run by the process of its lane.
    let start = |title: &str, variables: &str| {
        let new =
            format!("\"$HARNESS\" task new '{title}' --no-focus --check 'it is there :: check'");
        let made = world.sh(&[], &new);
        let task = made
            .split(['(', ')'])
            .find(|word| word.starts_with("T-demo"))
            .unwrap_or_else(|| panic!("{made}"));
        format!(
            "{variables} \"$HARNESS\" lane start {task} --max-iterations 1 && \"$HARNESS\" lane wait"
        )
    };
    let marks = "HARNESS_PROJECT=\"$PWD\" HARNESS_ENV=x ORCA_PANE_KEY=x";
    for (title, orca) in [
        ("alone", ""),
        ("in Orca", "ORCA_WORKTREE_ID=\"repo1::$HOME/repo\""),
    ] {
        let said = world.in_the_app(&start(title, &format!("{marks} {orca}")));
        assert!(!said.contains("Orca did not"), "{said}");
        for program in ["client", "check"] {
            let given = world.given(program);
            nothing_of_the_session_and_all_of_the_person(&given);
            for mark in [
                "HARNESS_SESSION",
                "HARNESS_PROJECT",
                "HARNESS_ENV",
                "ORCA_PANE_KEY",
            ] {
                assert!(
                    !given.iter().any(|name| name == mark),
                    "{title}: a lane is of no session, and its {program} got {mark}"
                );
            }
        }
    }
    let typed = std::fs::metadata(world.dir.join("typed"))
        .expect("Orca was asked")
        .len();
    assert!(typed < 1024, "{typed} bytes to type");

    world.sh(
        &["CLAUDE_CODE_EFFORT_LEVEL"],
        &start("from a terminal without a session", ""),
    );
    let given = world.given("client");
    assert!(given.iter().any(|name| name == "CLAUDE_CODE_EFFORT_LEVEL"));
}
