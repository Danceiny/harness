//! What a client that harness starts must not inherit: the variables of the Claude Code session around the command,
//! and of the app that hosts that session.
//!
//! A command run in a session gets all of its environment and passes it on, and a `claude` started with it takes
//! itself for part of that session. The desktop app's `CLAUDE_CODE_ENTRYPOINT` alone is enough: `claude` then ignores
//! the endpoint in the person's settings, as it is meant to in the app, and sends their token to the app's, which
//! refuses it. The token of the session's inbox would let a worker write to it.
//!
//! Listed, as read by 2026-12-30:
//!
//! - of Claude Code (2.1.288), what it sets for the commands it runs, what it clears itself before it starts a session
//!   apart from its own, and what it gives a session of Remote Control;
//! - of the desktop app (20.3155.2 for macOS), what it gives a session of its Code tab, by what one of them had and by
//!   the app's code. Cowork was not looked at.
//!
//! Not listed, and so passed on:
//!
//! - what <https://code.claude.com/docs/en/env-vars> gives to a person, even where the app sets it as well, as it does
//!   `ANTHROPIC_BASE_URL` and `API_TIMEOUT_MS`: a name does not say whose value it holds. `CLAUDE_ENV_FILE` is a
//!   person's too, a script to run before each command: only for some hooks does Claude Code put a file of the session
//!   in its place, and harness starts no client from a hook;
//! - what describes the endpoint in `ANTHROPIC_BASE_URL` and has to go where that goes, such as
//!   `CLAUDE_CODE_MODEL_CATALOG` and `CLAUDE_CODE_USE_GATEWAY`;
//! - what only forbids, such as `CLAUDE_CODE_SKIP_PLUGIN_*` and `CLAUDE_CODE_OFF_PERSONS_MACHINE`: a worker is not to
//!   be allowed more than the session.
//!
//! After a release, look again, in a session of the app and against that page, at the names only:
//! `awk 'BEGIN { for (name in ENVIRON) print name }'`.

/// Names that stand for themselves.
const NAMES: [&str; 88] = [
    // Set by Claude Code for what it runs: commands, hooks, servers.
    "AI_AGENT",
    "CLAUDECODE",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_EFFORT",
    "CLAUDE_JOB_DIR",
    "CLAUDE_PID",
    "CLAUDE_PROJECT_DIR",
    // Which session it is, whose, and what hosts it.
    "CLAUDE_AGENT_SDK_VERSION",
    "CLAUDE_CODE_ACCOUNT_UUID",
    "CLAUDE_CODE_ASKED_BY_CODE_TAB",
    "CLAUDE_CODE_DIAGNOSTICS_FILE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_ENTRYPOINT_ON_REQUESTS",
    "CLAUDE_CODE_ENVIRONMENT_KIND",
    "CLAUDE_CODE_EVAL_INTERVIEW_SESSION",
    "CLAUDE_CODE_IN_CLAUDES_TERMINAL",
    "CLAUDE_CODE_LAUNCHED_BY_SESSION_IDS",
    "CLAUDE_CODE_MARL_SORREL",
    "CLAUDE_CODE_MARL_SORREL_UNTIL",
    "CLAUDE_CODE_ORGANIZATION_UUID",
    "CLAUDE_CODE_PANE_FOLDER_HASH",
    "CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST",
    "CLAUDE_CODE_RATE_LIMIT_TIER",
    "CLAUDE_CODE_RESUME_REASON",
    "CLAUDE_CODE_RESUME_SOURCE_ALIVE",
    "CLAUDE_CODE_RESUME_TRANSCRIPT_PATH",
    "CLAUDE_CODE_SESSIONS_OAUTH_TOKEN",
    "CLAUDE_CODE_SIDE_CHAT",
    "CLAUDE_CODE_SPEND_TAGS",
    "CLAUDE_CODE_SUBSCRIPTION_TYPE",
    "CLAUDE_CODE_SYNC_SESSION_REFS",
    "CLAUDE_CODE_TAGS",
    "CLAUDE_CODE_TMUX_PREFIX",
    "CLAUDE_CODE_TMUX_PREFIX_CONFLICTS",
    "CLAUDE_CODE_TMUX_SESSION",
    "CLAUDE_CODE_USER_EMAIL",
    "CLAUDE_CODE_WORKER_EPOCH",
    "CLAUDE_HELPER_KEEPS_SENDER",
    "CLAUDE_RELAUNCH_SESSION_ADD_DIRS",
    "SESSION_INGRESS_URL",
    "USE_LOCAL_OAUTH",
    "USE_STAGING_OAUTH",
    // What the app can show and ask, and how it wants the session to behave.
    "CLAUDE_CODE_APPEND_PROMPT_HEAD",
    "CLAUDE_CODE_ARTIFACT_SHARE",
    "CLAUDE_CODE_AUTOUPDATER_DISABLED_BY_HOST",
    "CLAUDE_CODE_AWAIT_FIRST_MESSAGE",
    "CLAUDE_CODE_BLANK_LAUNCH_ENV",
    "CLAUDE_CODE_CLASSIFIER_SUMMARY",
    "CLAUDE_CODE_COORDINATOR_MODE",
    "CLAUDE_CODE_COWORK_FRAME_ARTIFACTS",
    "CLAUDE_CODE_DRAWS_OFFER_LINE",
    "CLAUDE_CODE_EAGER_FLUSH",
    "CLAUDE_CODE_EMIT_TOOL_USE_SUMMARIES",
    "CLAUDE_CODE_EMIT_USER_PROMPT_SUBMIT_HOOK_EVENTS",
    "CLAUDE_CODE_ENABLE_APPEND_SUBAGENT_PROMPT",
    "CLAUDE_CODE_ENABLE_ASK_USER_QUESTION_TOOL",
    "CLAUDE_CODE_ENABLE_BG_SHELL_PRESSURE_REAP",
    "CLAUDE_CODE_ENABLE_FUNCTION_HOOKS",
    "CLAUDE_CODE_EVAL_ALLOW_ARTIFACT_PUBLISH",
    "CLAUDE_CODE_EVAL_ALLOW_FLAG_OVERRIDES",
    "CLAUDE_CODE_EXIT_CAUSE_ON_STDERR",
    "CLAUDE_CODE_FIZZY_GROVE",
    "CLAUDE_CODE_HARBOR_KITE",
    "CLAUDE_CODE_INDEXED_SALAMANDER",
    "CLAUDE_CODE_INLINE_TOOLS",
    "CLAUDE_CODE_JOYFUL_DOVE",
    "CLAUDE_CODE_LANTERN_PRISM",
    "CLAUDE_CODE_MEMORY_SUBAGENT_APPEND",
    "CLAUDE_CODE_NOTIFICATIONS_HOST",
    "CLAUDE_CODE_OVERLOADED_RETRY_MAX_WAIT_MS",
    "CLAUDE_CODE_PLUGIN_ATTRIBUTION",
    "CLAUDE_CODE_PLUGIN_SOURCES",
    "CLAUDE_CODE_POLL_EVENT_DECLARATIONS",
    "CLAUDE_CODE_PROXY_SET_AFTER_START",
    "CLAUDE_CODE_REPORT_FINDINGS",
    "CLAUDE_CODE_SILENT_TURN_REMINDER_TEXT",
    "CLAUDE_CODE_SKILL_ATTRIBUTION",
    "CLAUDE_CODE_SKILL_PROPOSALS",
    "CLAUDE_CODE_SORTED_OTTER",
    "CLAUDE_CODE_SPARE_DEFER_ALL_MCP",
    "CLAUDE_CODE_STREAM_EVENT_HOLD_MS",
    "CLAUDE_CODE_SUBAGENT_PROMPT_SNAPSHOT",
    "CLAUDE_CODE_TERMINAL_MCP_TOOLS",
    "CLAUDE_CODE_UPFRONT_TOOLS",
    "CLAUDE_CODE_WAIT_FOR_MANAGED_PLUGINS",
    "CLAUDE_CODE_WEBFETCH_MCP_TOOL",
    "CLAUDE_PREVIEW_CLASSIFIER_FLOOR",
    "SYSTEM_REMINDER_MEMORY_CONTEXT",
];

/// Names by how they begin. Releases add to these, and that page gives none of them to a person.
const FAMILIES: [&str; 18] = [
    "CLAUDE_BG_",
    "CLAUDE_BRIDGE_",
    "CLAUDE_CHROME_",
    "CLAUDE_CODE_BRIDGE_",
    "CLAUDE_CODE_CHILD_",
    "CLAUDE_CODE_DESKTOP_",
    "CLAUDE_CODE_GROWTHBOOK_",
    "CLAUDE_CODE_HOST_",
    "CLAUDE_CODE_MCP_APPS_",
    "CLAUDE_CODE_MESSAGING_",
    "CLAUDE_CODE_POST_TURN_",
    "CLAUDE_CODE_QUESTION_",
    "CLAUDE_CODE_RELAUNCH_",
    "CLAUDE_CODE_SDK_",
    "CLAUDE_CODE_SESSION_",
    "CLAUDE_CODE_STARTER_",
    "CLAUDE_LAUNCHER_",
    "CLAUDE_SSH_",
];

/// How hard Claude thinks. It is a person's to set, and it outranks `--effort`, which is where the command of a tier
/// says so itself. Inside a session it is the level of that session, and a worker's is its role's; exported in a
/// terminal of the person's own it is meant for what they start there, and passed on.
const EFFORT: &str = "CLAUDE_CODE_EFFORT_LEVEL";

/// Only a session sets it, for the commands it runs. `CLAUDECODE` an IDE sets in its terminals as well.
const SESSION_ID: &str = "CLAUDE_CODE_SESSION_ID";

/// `true` in a session in the cloud, and in one of a self-hosted runner. The machine, or the runner's place on it, is
/// the session's there: the proxy to the network and the signing of commits need its id and token, and by
/// `CLAUDE_CODE_CHILD_SESSION` a `claude` that a command starts takes an id of its own, not that of the session. So
/// there all is passed on but the level of effort.
const CLOUD: &str = "CLAUDE_CODE_REMOTE";

/// What harness and Orca put on the session themselves: which one it is, in which checkout and terminal. They stay on
/// a client the session delegates to: it works for that session and there, and `harness gc` knows what a session left
/// running by the `HARNESS_SESSION` it was started with. A lane is no part of the session.
pub(crate) const MARKS: [&str; 4] = [
    "HARNESS_SESSION",
    "HARNESS_PROJECT",
    "HARNESS_ENV",
    "ORCA_PANE_KEY",
];

fn belongs(name: &str, inside: bool, cloud: bool) -> bool {
    if name == EFFORT {
        return inside;
    }
    let listed = NAMES.contains(&name) || FAMILIES.iter().any(|family| name.starts_with(family));
    listed && !cloud
}

/// The variables of this process that belong to the session around it, by name: what a client goes without.
pub(crate) fn of_the_session() -> Vec<String> {
    let inside = std::env::var_os(SESSION_ID).is_some_and(|id| !id.is_empty());
    let cloud = std::env::var_os(CLOUD).is_some_and(|value| value == "true");
    let names = std::env::vars_os().filter_map(|(name, _)| name.into_string().ok());
    names.filter(|name| belongs(name, inside, cloud)).collect()
}

/// [`of_the_session`] and [`MARKS`]: what a process that is no part of the session goes without.
pub(crate) fn all() -> Vec<String> {
    let mut names = of_the_session();
    names.extend(MARKS.map(str::to_string));
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_of_effort_belongs_to_the_session_only_inside_one() {
        assert!(belongs(EFFORT, true, false) && !belongs(EFFORT, false, false));
        assert!(belongs(SESSION_ID, true, false));
    }

    #[test]
    fn a_session_in_the_cloud_keeps_back_only_its_level_of_effort() {
        assert!(belongs(EFFORT, true, true));
        for name in [
            "CLAUDE_CODE_MESSAGING_TOKEN",
            "CLAUDE_CODE_MESSAGING_SOCKET",
            SESSION_ID,
            "CLAUDE_CODE_CHILD_SESSION",
            "CLAUDE_CODE_SESSION_ACCESS_TOKEN",
        ] {
            assert!(!belongs(name, true, true), "{name}");
        }
    }
}
