//! Configuration: built-in defaults, overlaid by the engineer's and the project's files.
//!
//! Everything a person may want to tune is a key in one of two TOML files:
//!
//! * `<machine home>/engineers/<name>/engineer.toml` — who this engineer is and how it works.
//! * `<repo>/.harness/project.toml` — what "verified" and "done" mean here.
//!
//! A project file can make this engineer stricter but never more permissive: it is content from a
//! repository, and opening a repository must not grant authority.
//!
//! A file is read as a whole and then deep-merged onto the defaults, so a table a person writes in part
//! (`[tiers.flash]` alone) keeps every default it does not name. Keys this module does not model are
//! kept out of the way rather than refused: a file written by a newer harness still loads.
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::bail;
use crate::levels::{GradeProfile, Ladder};
use crate::paths::{self, Project};
use crate::rules::Rule;
pub use crate::task_delivery::Policy as GitDelivery;
use crate::util::{self, HarnessError, Result};

/// Verification trails are kept at least 100 days: three calendar months can last 92 days, so 90 falls short.
pub const EVIDENCE_FLOOR_DAYS: i64 = 100;

const ENGINEER_TABLES: &[&str] = &[
    "engineer",
    "tiers",
    "roles",
    "runners",
    "notify",
    "archive",
    "retention",
    "mirror",
    "resources",
    "lanes",
    "auth",
    "stop",
    "route",
    "memory",
    "loopx",
    "inbox",
    "report",
    "brief",
    "run",
    "update",
    "profiles",
];
const PROJECT_TABLES: &[&str] = &[
    "project",
    "gates",
    "dod",
    "tools",
    "auth",
    "state",
    "sync",
    "core",
    "domains",
    "stacks",
    "org",
    "packs",
    "owners",
    "priority",
    "delivery",
    "risk",
    "lanes",
    "secrets",
    "audit",
    "time",
    "evidence",
    "git_delivery",
];

/// The precedence ladder a project uses when `[priority] ladder` is not stated: an
/// already-happened production failure outranks an exposure risk, a process gate, and hygiene.
/// Highest class first.
pub const DEFAULT_PRIORITY_LADDER: [&str; 4] = ["incident", "exposure", "gate", "hygiene"];

/// The default ladder as a owner list of class names.
pub fn default_priority_ladder() -> Vec<String> {
    DEFAULT_PRIORITY_LADDER
        .iter()
        .map(|class| class.to_string())
        .collect()
}

/// Pin to an organization-packs git repo (separate remote); harness loads read-only at `rev`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PacksConfig {
    pub remote: String,
    pub rev: String,
}

impl Default for PacksConfig {
    fn default() -> Self {
        Self {
            remote: String::new(),
            rev: String::new(),
        }
    }
}

// --- the engineer ---------------------------------------------------------------------------------------

/// Who this engineer is. One harness home is one engineer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Identity {
    pub id: String,
    pub name: String,
    /// backend, frontend, fullstack, sre, qa, data, mobile, architect … any role you can name
    pub role: String,
    /// One of `position::POSITIONS`, or empty: which basics are asked earlier, and who reads reports.
    pub works_as: String,
    /// What this engineer is strongest at.
    pub focus: Vec<String>,
    /// Display shorthand (e.g. `P5`); structured grade lives in [`IdentityLevel`] / profiles.
    pub level: String,
    /// Normative layer + label when set; empty fields fall back to [`Identity::level`].
    #[serde(default)]
    pub grade: IdentityLevel,
    /// Language for reports to people; empty follows the person.
    pub language: String,
    /// One line on how this engineer works.
    pub bio: String,
}

impl Default for Identity {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            role: "fullstack".to_string(),
            works_as: String::new(),
            focus: Vec::new(),
            level: String::new(),
            grade: IdentityLevel::default(),
            language: String::new(),
            bio: String::new(),
        }
    }
}

/// Structured default grade for the engineer (ladder tops at P10 / `company`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IdentityLevel {
    pub layer: String,
    pub label: String,
}

impl Default for IdentityLevel {
    fn default() -> Self {
        Self {
            layer: String::new(),
            label: String::new(),
        }
    }
}

/// A model tier: any agent CLI and any model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tier {
    pub agent: String,
    /// An alias the agent CLI resolves, or an exact model id; empty is the CLI's own default.
    pub model: String,
}

impl Default for Tier {
    fn default() -> Self {
        Self {
            agent: "claude".to_string(),
            model: String::new(),
        }
    }
}

/// How `harness delegate` and `harness drive` start one agent headless.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Runner {
    /// The command line, with `{prompt}` and `{model}` where they go.
    pub command: Vec<String>,
    pub extra: Vec<String>,
}

impl Default for Runner {
    fn default() -> Self {
        Self {
            command: Vec::new(),
            extra: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notify {
    /// The command that receives one JSON event on stdin; empty reaches nobody.
    pub command: String,
    pub timeout_seconds: u64,
}

impl Default for Notify {
    fn default() -> Self {
        Self {
            command: String::new(),
            timeout_seconds: 15,
        }
    }
}

/// Closed-task publish to the enterprise knowledge base (EKB).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArchiveConfig {
    /// When true and a sink is configured, `harness done` publishes the task snapshot.
    pub on_close: bool,
    /// Built-in sink: `lark-cli`. Ignored when `command` is set.
    pub backend: String,
    /// Any program; receives one JSON event on stdin and `HARNESS_EKB_*` env vars.
    pub command: String,
    pub timeout_seconds: u64,
    pub lark: ArchiveLarkConfig,
}

impl Default for ArchiveConfig {
    fn default() -> Self {
        Self {
            on_close: true,
            backend: String::new(),
            command: String::new(),
            timeout_seconds: 60,
            lark: ArchiveLarkConfig::default(),
        }
    }
}

/// `[mirror]`: an optional copy of each finished evidence record off this machine (#181).
///
/// `target` is a local directory (`dir:/path` or a plain path), or a shell command that receives the
/// redacted payload on stdin. Empty is off. A failed send is queued, never raised to the caller.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MirrorConfig {
    pub target: String,
    /// Also mirror a record from a path under the evidence store even when `target` is set after it
    /// was written; on by default so `evidence mirror <id>` works for older records too.
    pub on_write: bool,
}

impl Default for MirrorConfig {
    fn default() -> Self {
        Self {
            target: String::new(),
            on_write: true,
        }
    }
}

/// `lark-cli docs +create` target when `backend = "lark-cli"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArchiveLarkConfig {
    pub folder_token: String,
    pub wiki_token: String,
    pub parent_position: String,
    pub doc_format: String,
    pub as_identity: String,
    pub dry_run: bool,
}

impl Default for ArchiveLarkConfig {
    fn default() -> Self {
        Self {
            folder_token: String::new(),
            wiki_token: String::new(),
            parent_position: String::new(),
            doc_format: "markdown".to_string(),
            as_identity: String::new(),
            dry_run: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Retention {
    pub evidence_days: i64,
    /// The value the file stated when it was below the floor and was raised to it; not written back.
    #[serde(skip)]
    pub raised_from: Option<i64>,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            evidence_days: EVIDENCE_FLOOR_DAYS,
            raised_from: None,
        }
    }
}

/// Tasks worked on in the background, each in its own worktree ([`crate::lanes`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lanes {
    /// How many work at once on this machine; 0 goes by the time mode of the task.
    pub most: usize,
    /// Let Orca make the worktree and show the lane, when the front session runs in Orca.
    pub orca: bool,
}

impl Default for Lanes {
    fn default() -> Self {
        Self {
            most: 0,
            orca: true,
        }
    }
}

/// What sessions leave behind, and when the machine is short of something ([`crate::reclaim`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Resources {
    /// Give back processes, containers and worktrees by itself once their session or time is over.
    pub auto_reclaim: bool,
    /// Trusted workspace for pressured cache recovery. Empty selects ~/work for the default home.
    pub cache_workspace: String,
    /// Say so once when a file system harness works on is this full; 0 never does.
    pub disk_percent: f64,
    /// Say so once when the five-minute load per core is this high; 0 never does.
    pub load_per_core: f64,
    /// Say so once when this much of the machine's memory is in use; 0 never does.
    pub memory_percent: f64,
}

impl Default for Resources {
    fn default() -> Self {
        Self {
            auto_reclaim: true,
            cache_workspace: String::new(),
            disk_percent: 90.0,
            load_per_core: 2.0,
            memory_percent: 90.0,
        }
    }
}

/// Whether an installed release keeps itself current. Read before any project is known (`update.rs`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateConfig {
    pub auto: bool,
    /// Engineers on other machines (`@ada`) who try a release first: this machine waits for their word.
    pub after: String,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            auto: true,
            after: String::new(),
        }
    }
}

/// Authorization: how often the same yes makes a standing grant, and who may answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuthConfig {
    /// Consecutive approvals of the same thing after which the approval becomes a standing grant.
    pub auto_after: i64,
    pub request_ttl_hours: i64,
    pub approval_ttl_hours: i64,
    /// `auto`, `always` or `never`: whether the agent tool's own permission prompt may ask for harness.
    pub native_prompt: String,
    /// Chat bridges allowed to relay the human's decisions (`HARNESS_HUMAN_CHANNEL=<name>`).
    pub channels: Vec<String>,
    /// Who speaks through a registered channel, by channel name: `codex = "Li Si"`. Recorded as
    /// the approver or signer when a decision comes through it; absent or empty, `unverified` (#234).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub channel_identity: BTreeMap<String, String>,
    /// An `approve R-…` typed in the agent's chat counts as the human's answer.
    pub chat_approval: bool,
    /// Branches a force-push or a delete must be approved for; the remote's default branch always is.
    pub protected_branches: Vec<String>,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            auto_after: 3,
            request_ttl_hours: 24,
            approval_ttl_hours: 4,
            native_prompt: "auto".to_string(),
            channels: Vec::new(),
            channel_identity: BTreeMap::new(),
            chat_approval: true,
            protected_branches: [
                "main",
                "master",
                "trunk",
                "develop",
                "release",
                "release/*",
                "release-*",
                "prod",
                "production",
            ]
            .iter()
            .map(|branch| branch.to_string())
            .collect(),
            rest: Map::new(),
        }
    }
}

/// The route checkpoint hint (M3, #257): a note, never a refusal, when one command keeps failing
/// without the tree changing or when a long stretch goes by without a checkpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RouteConfig {
    /// Emit the hint at all. Off turns the counters and the note off; nothing is blocked either way.
    pub enabled: bool,
    /// Consecutive failures of the same normalized command, with no tree change in between, before one note.
    pub same_command_failures: i64,
    /// Share of the time left at the last checkpoint that may pass before the note fires.
    pub checkpoint_fraction: f64,
    /// Floor of that interval in minutes, so a short deadline does not ask for a note every few minutes.
    pub min_minutes: i64,
}

impl Default for RouteConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            same_command_failures: 3,
            checkpoint_fraction: 0.25,
            min_minutes: 30,
        }
    }
}

/// The stop gate, and the way out of a wall the agent cannot get past.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StopConfig {
    pub enforce: bool,
    /// After this many refusals without progress the task is marked stalled, the human is told, and the session may stop.
    pub max_blocks_without_progress: i64,
    pub max_blocks_same_gaps: i64,
    /// Whatever the reasons, no more stops than this are refused until the human writes again.
    pub max_blocks_per_turn: i64,
    /// With nothing in hand and tasks waiting, a stop is refused once with the next task named.
    pub advance_queue: bool,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for StopConfig {
    fn default() -> Self {
        Self {
            enforce: true,
            max_blocks_without_progress: 3,
            max_blocks_same_gaps: 10,
            max_blocks_per_turn: 12,
            advance_queue: true,
            rest: Map::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenVikingConfig {
    pub url: String,
    pub api_key_env: String,
    pub config_file: String,
    pub timeout_seconds: u64,
}

impl Default for OpenVikingConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            api_key_env: "OPENVIKING_API_KEY".to_string(),
            config_file: String::new(),
            timeout_seconds: 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryConfig {
    /// `auto`, `files` or `openviking`.
    pub backend: String,
    pub recall_in_brief: bool,
    pub recall_limit: i64,
    /// Whether harness writes candidates down by itself. Preserve an explicit opt-out.
    #[serde(skip_serializing_if = "is_enabled")]
    pub auto: bool,
    pub openviking: OpenVikingConfig,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            backend: "auto".to_string(),
            recall_in_brief: true,
            recall_limit: 3,
            auto: true,
            openviking: OpenVikingConfig::default(),
            rest: Map::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopxConfig {
    pub mirror: bool,
}

impl Default for LoopxConfig {
    fn default() -> Self {
        Self { mirror: true }
    }
}

/// Runtime bridge for semantic **task** recall (`task suggest-context`, `inquire --suggest`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskRecallConfig {
    /// `auto` | `none` | `openviking` | `command`
    pub provider: String,
    /// Shell: JSON request on stdin, JSON response on stdout (`suggest_tasks`).
    pub suggest: String,
    /// Shell: optional `index_task` JSON on stdin when a task closes (best effort).
    pub index: String,
    pub timeout_seconds: u64,
}

impl Default for TaskRecallConfig {
    fn default() -> Self {
        Self {
            provider: "auto".to_string(),
            suggest: "harness task-recall bridge".to_string(),
            index: "harness task-recall bridge".to_string(),
            timeout_seconds: 8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InboxConfig {
    /// A session may not stop while one of the human's messages is not triaged.
    pub require_triage: bool,
    pub max_chars: i64,
}

impl Default for InboxConfig {
    fn default() -> Self {
        Self {
            require_triage: true,
            max_chars: 4000,
        }
    }
}

/// The shape of a report, checked by `harness report lint` and, at the stop, on the last message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportConfig {
    pub enforce_on_stop: bool,
    /// Who reads this engineer's reports unless the task names somebody else; empty: nobody in particular.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub audience: String,
    /// Count formatting-only issues without blocking ordinary replies when explicitly enabled.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub advisory_reply_style: bool,
    /// Messages up to this width still have their identifiers checked.
    pub lint_over_chars: i64,
    /// The conclusion, the first paragraph; a paragraph below it may run to three of these.
    pub lead_max_chars: i64,
    pub max_chars: i64,
    pub max_highlights: i64,
    /// Flag vague hedging in the opening conclusion (e.g. "probably", "mostly done", "基本完成").
    pub check_hedging: bool,
}

impl Default for ReportConfig {
    fn default() -> Self {
        Self {
            enforce_on_stop: true,
            audience: String::new(),
            advisory_reply_style: false,
            lint_over_chars: 800,
            lead_max_chars: 200,
            max_chars: 6000,
            max_highlights: 5,
            check_hedging: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BriefConfig {
    pub max_chars: i64,
    /// Which layout the session brief uses: `default` (the recorded order, tail added while it fits)
    /// or `trimmed` (must-have fields first, compact optional lines, a smaller optional budget).
    pub mode: String,
}

impl Default for BriefConfig {
    fn default() -> Self {
        Self {
            max_chars: crate::brief::DEFAULT_MAX_CHARS as i64,
            mode: "default".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunConfig {
    pub max_iterations: i64,
    /// How long `harness drive` may keep an agent on one task.
    pub time_limit: String,
}

impl Default for RunConfig {
    fn default() -> Self {
        Self {
            max_iterations: 6,
            time_limit: "2h".to_string(),
        }
    }
}

/// The engineer's `engineer.toml`, with every default filled in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineerConfig {
    pub engineer: Identity,
    /// Model tiers by name. The flagship thinks (design, review, hard debugging); the flash tier does (most execution).
    pub tiers: BTreeMap<String, Tier>,
    /// A role names the tier that does its work.
    pub roles: BTreeMap<String, String>,
    pub runners: BTreeMap<String, Runner>,
    pub notify: Notify,
    pub archive: ArchiveConfig,
    pub retention: Retention,
    /// Optional copy of finished evidence off this machine (#181): off unless `target` is set.
    pub mirror: MirrorConfig,
    pub auth: AuthConfig,
    pub environments: Environments,
    pub stop: StopConfig,
    /// Route checkpoint hint (M3, #257): a note when one command keeps failing or a checkpoint is overdue.
    pub route: RouteConfig,
    pub memory: MemoryConfig,
    pub loopx: LoopxConfig,
    pub inbox: InboxConfig,
    pub report: ReportConfig,
    pub brief: BriefConfig,
    pub run: RunConfig,
    pub task_recall: TaskRecallConfig,
    pub update: UpdateConfig,
    pub resources: Resources,
    pub lanes: Lanes,
    /// Channel grades by domain × stack (P5–P10 profiles).
    #[serde(default)]
    pub profiles: Vec<GradeProfile>,
}

impl Default for EngineerConfig {
    fn default() -> Self {
        let mut tiers = BTreeMap::new();
        tiers.insert(
            "flagship".to_string(),
            Tier {
                agent: "claude".to_string(),
                model: "opus".to_string(),
            },
        );
        tiers.insert(
            "flash".to_string(),
            Tier {
                agent: "claude".to_string(),
                model: "haiku".to_string(),
            },
        );
        let roles = [
            ("architect", "flagship"),
            ("planner", "flagship"),
            ("reviewer", "flagship"),
            ("debugger", "flagship"),
            ("coder", "flash"),
            ("tester", "flash"),
            ("runner", "flash"),
            ("scribe", "flash"),
        ]
        .into_iter()
        .map(|(role, tier)| (role.to_string(), tier.to_string()))
        .collect();
        let mut runners = BTreeMap::new();
        runners.insert(
            "claude".to_string(),
            Runner {
                command: ["claude", "-p", "{prompt}", "--model", "{model}"]
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
                extra: Vec::new(),
            },
        );
        runners.insert(
            "codex".to_string(),
            Runner {
                command: [
                    "codex",
                    "exec",
                    "-m",
                    "{model}",
                    "-s",
                    "workspace-write",
                    "{prompt}",
                ]
                .iter()
                .map(|s| s.to_string())
                .collect(),
                extra: Vec::new(),
            },
        );
        Self {
            engineer: Identity::default(),
            tiers,
            roles,
            runners,
            notify: Notify::default(),
            archive: ArchiveConfig::default(),
            retention: Retention::default(),
            mirror: MirrorConfig::default(),
            auth: AuthConfig::default(),
            environments: Environments::default(),
            update: UpdateConfig::default(),
            resources: Resources::default(),
            lanes: Lanes::default(),
            stop: StopConfig::default(),
            route: RouteConfig::default(),
            memory: MemoryConfig::default(),
            // placeholders filled below — profiles default empty
            profiles: Vec::new(),
            loopx: LoopxConfig::default(),
            inbox: InboxConfig::default(),
            report: ReportConfig::default(),
            brief: BriefConfig::default(),
            run: RunConfig::default(),
            task_recall: TaskRecallConfig::default(),
        }
    }
}

// --- the project ----------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectIdentity {
    /// Set false to keep new intent batches in preview mode during a rolling upgrade.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_lifecycle: Option<bool>,
    /// ``owner-repo``; empty derives it from the origin URL.
    pub id: String,
    pub name: String,
    /// The branch a task's change is measured from; empty is the remote's default.
    pub base: String,
}

impl Default for ProjectIdentity {
    fn default() -> Self {
        Self {
            task_lifecycle: None,
            id: String::new(),
            name: String::new(),
            base: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gates {
    /// The one command that says this tree is good; empty closes tasks without a verification run.
    pub verify: String,
    pub timeout_minutes: i64,
    /// Ownership layers (e.g. `system`, `cross_org`, `platform`, `P7`–`P10`, `2-2`–`4-1`) that
    /// automatically require an evidence-backed `harness interrogate` report before stopping.
    pub interrogate_layers: Vec<String>,
    /// Require `--recommend` on `harness task block` so escalations carry options and a recommendation.
    pub require_block_recommendation: bool,
    /// Parts of the gate that need not run again while the files they read stay the same.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub part: Vec<GatePart>,
    /// Inputs beyond the tree that decide whether a remembered verification result still holds:
    /// a toolchain command, a dependency file, an environment variable (#105). Empty keeps the
    /// cache key exactly what it was before these existed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub input: Vec<CacheInput>,
}

/// One declared input of the verification cache key: `kind = "command" | "toolchain" | "file" | "env"`.
/// `command` and `toolchain` run `value` in the repository root and hash its exit code and stdout;
/// `file` hashes the content of the file at `value` (or an explicit "absent" token); `env` hashes
/// the value of the environment variable `value` (never the value itself).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CacheInput {
    pub kind: String,
    pub value: String,
}

impl CacheInput {
    pub fn is_usable(&self) -> bool {
        matches!(self.kind.trim(), "command" | "toolchain" | "file" | "env")
            && !self.value.trim().is_empty()
    }
}

/// One part of the verification gate: a command, and every tracked or untracked file that can change
/// its answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GatePart {
    pub id: String,
    pub run: String,
    /// Globs; `!` in front leaves files out again.
    pub reads: Vec<String>,
    /// A live check: never cached, never remembered, never joined in flight — it always runs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub live: bool,
}

impl GatePart {
    pub fn covers(&self, path: &str) -> bool {
        covers(&self.reads, path)
    }
}

impl Gates {
    /// The parts, or why they cannot be used. One bad part spoils them all: leaving it out would leave
    /// out its check.
    pub fn parts(&self) -> std::result::Result<&[GatePart], String> {
        let mut seen = std::collections::BTreeSet::new();
        for part in &self.part {
            let id = part.id.trim();
            if id.is_empty() || !seen.insert(id) {
                return Err(format!(
                    "[[gates.part]] `{id}`: every part needs an id of its own"
                ));
            }
            if part.run.trim().is_empty() {
                return Err(format!("[[gates.part]] `{id}`: `run` is empty"));
            }
            if !part
                .reads
                .iter()
                .any(|glob| !glob.trim().is_empty() && !glob.starts_with('!'))
            {
                return Err(format!("[[gates.part]] `{id}`: `reads` names no file"));
            }
        }
        Ok(&self.part)
    }
}

impl Default for Gates {
    fn default() -> Self {
        Self {
            verify: String::new(),
            timeout_minutes: 30,
            interrogate_layers: Vec::new(),
            require_block_recommendation: false,
            part: Vec::new(),
            input: Vec::new(),
        }
    }
}

/// An extra Definition-of-Done item for every task in the repository.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectItem {
    pub id: String,
    pub text: String,
    /// The command that decides it; empty is one the agent must attest with evidence.
    pub run: String,
    /// Limits the item to changes that touch matching paths; empty is every task.
    #[serde(rename = "when")]
    pub when: Vec<String>,
    /// Which test level it is, one of [`TEST_LEVELS`]; empty is none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub level: String,
    /// What the run must be about, `hw` → `B` (#236). The check is not started on anything else.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub on: BTreeMap<String, String>,
    /// For each key of `on`, the command that prints what the run is about now.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub read: BTreeMap<String, String>,
    /// What the run's environment must satisfy, beyond `on` (H8): constraints per fact key, as
    /// [`crate::testbed::spec::Spec::parse`] reads them.
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub env: Map<String, Value>,
    /// The provider that identifies the environment for the keys `read` does not cover, by the name
    /// of its manifest.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub provider: String,
    /// A live check: never cached, never remembered, never joined in flight — it always runs.
    #[serde(default)]
    pub live: bool,
    /// Who signs this item off, a person or a role (#234). With `run` empty the item is closed by
    /// their sign-off alone (`harness dod attest <id>` in a human's own terminal or channel); with
    /// `run` set both the run and the sign-off must hold.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub signer: String,
    /// Beyond the least a change owes: left out, and said so, when the time for further checks is spent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub further: bool,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for ProjectItem {
    fn default() -> Self {
        Self {
            id: String::new(),
            text: String::new(),
            run: String::new(),
            when: Vec::new(),
            level: String::new(),
            on: BTreeMap::new(),
            read: BTreeMap::new(),
            env: Map::new(),
            provider: String::new(),
            live: false,
            signer: String::new(),
            further: false,
            rest: Map::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DodConfig {
    /// Require a fresh workflow verdict in addition to the project's normal gate.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub workflow: bool,
    /// Generic items switched off here, by name.
    pub disable: Vec<String>,
    pub item: Vec<ProjectItem>,
}

impl Default for DodConfig {
    fn default() -> Self {
        Self {
            workflow: false,
            disable: Vec::new(),
            item: Vec::new(),
        }
    }
}

/// One of the project's operations: `harness x <name>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tool {
    pub run: String,
    pub about: String,
    /// The scenario when the operation cannot be undone; empty is "it can".
    pub scenario: String,
    pub scope: String,
    /// `logs`, `monitoring`, `release` or `rollback`.
    pub kind: String,
    /// What it takes, in words: `<service> [--since 1h]`.
    pub args: String,
    /// The command that rehearses it and changes nothing.
    pub dry_run: String,
    /// The operation that undoes it.
    pub rollback: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for Tool {
    fn default() -> Self {
        Self {
            run: String::new(),
            about: String::new(),
            scenario: String::new(),
            scope: String::new(),
            kind: String::new(),
            args: String::new(),
            dry_run: String::new(),
            rollback: String::new(),
            rest: Map::new(),
        }
    }
}

/// A yes an operation needs before it runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    pub scenario: String,
    /// The operation's name when the file gives none.
    pub scope: String,
}

impl Approval {
    pub fn new(name: &str, scenario: &str, scope: &str) -> Option<Approval> {
        (!scenario.is_empty()).then(|| Approval {
            scenario: scenario.to_string(),
            scope: if scope.is_empty() { name } else { scope }.to_string(),
        })
    }
}

impl Tool {
    /// The approval this entry asks for, when it asks for one.
    pub fn approval(&self, name: &str) -> Option<Approval> {
        Approval::new(name, &self.scenario, &self.scope)
    }
}

/// Names of clusters, namespaces and hosts, beyond the ones that say `prod` themselves.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Environments {
    pub production: Vec<String>,
    /// Never production, whatever the name says.
    pub local: Vec<String>,
}

/// A project can say that a name is production; only the engineer can say that one is not.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectEnvironments {
    pub production: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectAuth {
    /// Project-specific irreversible actions, added to the built-in scenarios.
    pub rule: Vec<Rule>,
    pub protected_branches: Vec<String>,
}

impl Default for ProjectAuth {
    fn default() -> Self {
        Self {
            rule: Vec::new(),
            protected_branches: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StateConfig {
    /// Where task records used to live, inside the workspace. Tasks belong to the engineer now
    /// (`paths::tasks_dir()`), so this key no longer decides where tasks are written; it is still
    /// parsed so old files load, and an old repository's remnant state dir stays excluded from the
    /// checks that measure what changed.
    pub dir: String,
}

impl Default for StateConfig {
    fn default() -> Self {
        Self {
            dir: ".harness/tasks".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncConfig {
    pub auto_commit: bool,
    pub auto_push: bool,
    pub message: String,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            auto_commit: true,
            auto_push: true,
            message: "chore(harness): {action} {task} — {summary}".to_string(),
        }
    }
}

/// The `[core]` table: the paths whose dependencies are the human's to decide (H7). A repository
/// that declares nothing is asked nothing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoreConfig {
    /// Globs against a file's path from the repository's root: `*` stops at a `/`, `**` does not.
    pub path: Vec<String>,
    /// Regular expressions, each tried against one line of a core-path file at a time. A line that
    /// matches one is a dependency of the path: an import of a client package, a call that leaves
    /// the process, a queue it publishes to.
    pub dependency: Vec<String>,
    /// Globs of request paths that owe a call chain (M6) and nothing else: a change under one
    /// carries its hop table, and no dependency line of theirs is put to a person (H7). The answer
    /// to "may a path ask for a chain without asking about dependencies": yes, declared here, in
    /// the one table the contract already protects — taking a glob out of this list is a weakening
    /// like any other, so what a project promised to describe it cannot quietly stop describing.
    pub chain: Vec<String>,
}

/// The `[evidence]` table: what a recorded gate or check keeps with its record (H2, #265).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EvidenceConfig {
    /// Globs against a file's path from the repository's root: a file matching one that was written
    /// during a gate or check run is kept with the record. `!` in front leaves files out again.
    pub artifacts: Vec<String>,
}

/// Problem domains this repository participates in (shared across repos).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DomainsConfig {
    pub ids: Vec<String>,
}

impl Default for DomainsConfig {
    fn default() -> Self {
        Self { ids: Vec::new() }
    }
}

/// Language / framework stacks this repository uses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StacksConfig {
    pub ids: Vec<String>,
}

impl Default for StacksConfig {
    fn default() -> Self {
        Self { ids: Vec::new() }
    }
}

/// Organization pack: ladder mapping through P10.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OrgConfig {
    pub ladder: Ladder,
}

impl Default for OrgConfig {
    fn default() -> Self {
        Self {
            ladder: Ladder::default(),
        }
    }
}

/// `[risk.low]` and `[risk.high]`: the checks a change owes by what it touches (M2).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RiskConfig {
    pub low: RiskLevel,
    pub high: RiskLevel,
}

/// The test levels, from the closest to the code to the closest to the user.
pub const TEST_LEVELS: [&str; 4] = ["unit", "integration", "api", "e2e"];

/// How high a test level stands; None when it is no level.
pub fn test_level(name: &str) -> Option<usize> {
    TEST_LEVELS.iter().position(|level| *level == name)
}

/// One risk level: the paths that put a change there, and the commands it owes. A level without
/// both is not declared.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RiskLevel {
    /// Globs against a file's path from the repository's root; `!` in front leaves files out again.
    #[serde(deserialize_with = "crate::rules::one_or_many::deserialize")]
    pub path: Vec<String>,
    #[serde(deserialize_with = "crate::rules::one_or_many::deserialize")]
    pub run: Vec<String>,
    /// `high` only: the lowest test level a check of this change has to be at (M8).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub level: String,
}

impl RiskLevel {
    /// Whether the project names this level at all.
    pub fn declared(&self) -> bool {
        !self.path.is_empty()
    }

    pub fn covers(&self, path: &str) -> bool {
        covers(&self.path, path)
    }

    /// As it is compared and used: trimmed, no blanks; nothing at all when half of it is missing.
    pub fn neat(&self) -> Self {
        let neat = |values: &[String]| -> Vec<String> {
            values
                .iter()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .collect()
        };
        let level = Self {
            path: neat(&self.path),
            run: neat(&self.run),
            level: self.level.trim().to_string(),
        };
        if level.path.is_empty() || level.run.is_empty() && level.level.is_empty() {
            Self::default()
        } else {
            level
        }
    }
}

/// Whether one of `globs` matches `path` and none with a `!` in front does.
fn covers(globs: &[String], path: &str) -> bool {
    let matches = |pattern: &str| util::glob_match(path, pattern);
    globs
        .iter()
        .any(|glob| !glob.starts_with('!') && matches(glob))
        && !globs
            .iter()
            .any(|glob| glob.strip_prefix('!').is_some_and(matches))
}

/// The project's precedence classes for task severity (`[priority] ladder`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PriorityConfig {
    /// Classes from highest precedence to lowest; the default is
    /// `incident > exposure > gate > hygiene`. A task's `--severity` must name one of these.
    pub ladder: Vec<String>,
}

impl Default for PriorityConfig {
    fn default() -> Self {
        Self {
            ladder: default_priority_ladder(),
        }
    }
}

/// `[priority] ladder` made neat: trimmed, lowercase, unique class words, in order.
fn neat_ladder(path: &Path, ladder: &[String]) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for entry in ladder {
        let class = entry.trim().to_lowercase();
        if class.is_empty()
            || !class
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            bail!(
                "{}: [priority] ladder class {:?} must be a lowercase word (letters, digits, - or _)",
                path.display(),
                entry
            );
        }
        if out.contains(&class) {
            bail!(
                "{}: [priority] ladder lists `{class}` twice",
                path.display()
            );
        }
        out.push(class);
    }
    if out.is_empty() {
        bail!(
            "{}: [priority] ladder must name at least one class (the default is {})",
            path.display(),
            DEFAULT_PRIORITY_LADDER.join(" > ")
        );
    }
    Ok(out)
}

/// Who owns which directory tree: `[[owners.area]]` in project.toml. A change that touches two
/// owners or more needs an owner map in the handoff (M4, Conway's law).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OwnerArea {
    pub owner: String,
    /// Globs against a file's path from the repository's root (`payments/**`).
    #[serde(
        rename = "path",
        deserialize_with = "crate::rules::one_or_many::deserialize",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub path: Vec<String>,
}

impl Default for OwnerArea {
    fn default() -> Self {
        Self {
            owner: String::new(),
            path: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OwnersConfig {
    #[serde(rename = "area")]
    pub areas: Vec<OwnerArea>,
}

impl Default for OwnersConfig {
    fn default() -> Self {
        Self { areas: Vec::new() }
    }
}

/// Optional prompts for complex tasks. Existing plans remain checked when disabled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanningConfig {
    pub enabled: bool,
}

fn is_enabled(value: &bool) -> bool {
    *value
}

impl Default for PlanningConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl PlanningConfig {
    fn unset(&self) -> bool {
        self.enabled
    }
}

/// `<repo>/.harness/project.toml`, with every default filled in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectConfig {
    #[serde(default, skip_serializing_if = "PlanningConfig::unset")]
    pub planning: PlanningConfig,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub delivery: crate::remote::Policies,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_delivery: Option<GitDelivery>,
    pub project: ProjectIdentity,
    pub gates: Gates,
    pub dod: DodConfig,
    pub tools: BTreeMap<String, Tool>,
    pub auth: ProjectAuth,
    pub environments: ProjectEnvironments,
    pub state: StateConfig,
    pub sync: SyncConfig,
    pub core: CoreConfig,
    /// `[evidence]`: artifact paths whose files a gate or check run keeps when written during it.
    #[serde(default, skip_serializing_if = "EvidenceConfig::unset")]
    pub evidence: EvidenceConfig,
    #[serde(default)]
    pub domains: DomainsConfig,
    #[serde(default)]
    pub stacks: StacksConfig,
    #[serde(default)]
    pub org: OrgConfig,
    #[serde(default)]
    pub packs: PacksConfig,
    #[serde(default)]
    pub owners: OwnersConfig,
    #[serde(default)]
    pub priority: PriorityConfig,
    pub risk: RiskConfig,
    #[serde(default, skip_serializing_if = "LanesConfig::unset")]
    pub lanes: LanesConfig,
    /// `[time.<mode>]`: this project's numbers for a time mode ([`crate::clock::limits`]).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub time: BTreeMap<String, TimeLimits>,
    #[serde(default, skip_serializing_if = "SecretsConfig::unset")]
    pub secrets: SecretsConfig,
    #[serde(default, skip_serializing_if = "AuditConfig::unset")]
    pub audit: AuditConfig,
    /// `[[upkeep]]` as written: a wrong item is told by name there and spoils nothing else ([`crate::upkeep`]).
    #[serde(skip_serializing_if = "Value::is_null")]
    pub upkeep: Value,
    /// `[[freeze]]`: change freeze windows, during which standing grants do not count.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub freeze: Vec<FreezeWindow>,
}

/// One `[[freeze]]` window of a project: from `from` (inclusive) until `until` (exclusive), in an
/// ISO 8601 instant or a wall clock read in `timezone` (`+08:00`, `UTC`, ...).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FreezeWindow {
    pub from: String,
    pub until: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub timezone: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mode: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenarios: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<String>,
}

/// `[time.<mode>]`; what is left out keeps the built-in number.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TimeLimits {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lanes: Option<usize>,
    /// Durations: `15m`, `2h`; `0m` is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<String>,
}

impl TimeLimits {
    /// The built-in limits of a mode with these numbers in their place.
    pub fn over(&self, base: crate::clock::Limits) -> Result<crate::clock::Limits> {
        let time = |said: &Option<String>, or: chrono::TimeDelta| match said {
            Some(text) if text.trim() == "0" => Ok(chrono::TimeDelta::zero()),
            Some(text) => util::parse_duration(text).and_then(|time| {
                if time < chrono::TimeDelta::zero() {
                    bail!("`{text}` is less than nothing");
                }
                Ok(time)
            }),
            None => Ok(or),
        };
        if self.lanes == Some(0) {
            bail!("`lanes = 0` lets nothing run: 1 is the least");
        }
        Ok(crate::clock::Limits {
            lanes: self.lanes.unwrap_or(base.lanes),
            wait: time(&self.wait, base.wait)?,
            checks: time(&self.checks, base.checks)?,
        })
    }
}

fn check_time(path: &Path, table: &BTreeMap<String, TimeLimits>) -> Result<()> {
    for (name, said) in table {
        let Some(mode) = crate::clock::MODES
            .into_iter()
            .find(|mode| mode.as_str() == name)
        else {
            let known = crate::clock::MODES.map(|mode| mode.as_str()).join(", ");
            bail!(
                "{}: [time.{name}]: a time mode is one of {known}",
                path.display()
            );
        };
        said.over(crate::clock::limits(mode)).map_err(|error| {
            HarnessError::new(format!(
                "{}: [time.{name}]: {}",
                path.display(),
                error.message
            ))
        })?;
    }
    Ok(())
}

/// `[audit]`: whether what runs without a question is written down, and how much of it is kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuditConfig {
    pub on: bool,
    pub days: i64,
    pub megabytes: i64,
}

impl Default for AuditConfig {
    fn default() -> Self {
        Self {
            on: true,
            days: 30,
            megabytes: 5,
        }
    }
}

impl AuditConfig {
    fn unset(&self) -> bool {
        *self == Self::default()
    }
}

/// `[secrets]`: the project's baseline for what a yes to a credential is good for (`harness secret run`). The
/// human sees the terms in every request, and changes them there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SecretsConfig {
    /// `once`, `task`, `today`, a duration or a time.
    #[serde(rename = "for")]
    pub lasts: String,
    /// `one` or `any` command of the task.
    pub commands: String,
}

impl Default for SecretsConfig {
    fn default() -> Self {
        Self {
            lasts: "task".to_string(),
            commands: "one".to_string(),
        }
    }
}

impl SecretsConfig {
    fn unset(&self) -> bool {
        *self == Self::default()
    }
}

/// `[lanes]` of a project: its own baseline for work in the background ([`crate::lanes`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LanesConfig {
    /// Fewer at once than the time mode or the engineer allows; 0 states nothing.
    pub limit: i64,
}

impl LanesConfig {
    fn unset(&self) -> bool {
        self.limit == 0
    }
}

impl EvidenceConfig {
    fn unset(&self) -> bool {
        self.artifacts.is_empty()
    }
}

impl Default for ProjectConfig {
    fn default() -> Self {
        Self {
            planning: PlanningConfig::default(),
            delivery: BTreeMap::new(),
            git_delivery: None,
            project: ProjectIdentity::default(),
            gates: Gates::default(),
            dod: DodConfig::default(),
            tools: BTreeMap::new(),
            auth: ProjectAuth::default(),
            environments: ProjectEnvironments::default(),
            state: StateConfig::default(),
            sync: SyncConfig::default(),
            core: CoreConfig::default(),
            evidence: EvidenceConfig::default(),
            domains: DomainsConfig::default(),
            stacks: StacksConfig::default(),
            org: OrgConfig::default(),
            packs: PacksConfig::default(),
            owners: OwnersConfig::default(),
            priority: PriorityConfig::default(),
            risk: RiskConfig::default(),
            time: BTreeMap::new(),
            lanes: LanesConfig::default(),
            secrets: SecretsConfig::default(),
            audit: AuditConfig::default(),
            upkeep: Value::Null,
            freeze: Vec::new(),
        }
    }
}

// --- reading --------------------------------------------------------------------------------------------

thread_local! {
    static LENIENT: Cell<bool> = const { Cell::new(false) };
    static CACHE: RefCell<BTreeMap<PathBuf, EngineerConfig>> = RefCell::new(BTreeMap::new());
    static PROBLEMS: RefCell<BTreeMap<PathBuf, String>> = RefCell::new(BTreeMap::new());
}

/// Hooks read engineer.toml leniently: a broken file means the defaults and a [`problem`], not a dead
/// gate. Returns the previous setting; whatever was loaded under the other setting is forgotten.
pub fn lenient(on: bool) -> bool {
    let previous = LENIENT.with(|cell| cell.replace(on));
    if previous != on {
        CACHE.with(|cache| cache.borrow_mut().clear());
    }
    previous
}

/// Why engineer.toml could not be read the last time it was loaded leniently, or ``.
pub fn problem() -> String {
    let _ = load_engineer();
    PROBLEMS.with(|problems| {
        problems
            .borrow()
            .get(&paths::engineer_config())
            .cloned()
            .unwrap_or_default()
    })
}

/// Nothing cached survives: call it after the file changed.
pub fn forget() {
    CACHE.with(|cache| cache.borrow_mut().clear());
    PROBLEMS.with(|problems| problems.borrow_mut().clear());
    // The id derived from a repository is cached beside the configuration that would have named it.
    crate::paths::forget_derived();
}

pub fn load_engineer() -> Result<EngineerConfig> {
    let path = paths::engineer_config();
    if let Some(cached) = CACHE.with(|cache| cache.borrow().get(&path).cloned()) {
        return Ok(cached);
    }
    let loaded = read_engineer(&path, LENIENT.with(|cell| cell.get()));
    PROBLEMS.with(|problems| {
        let mut problems = problems.borrow_mut();
        match loaded
            .as_ref()
            .ok()
            .map(|read| read.problem.as_str())
            .unwrap_or("")
        {
            "" => {
                problems.remove(&path);
            }
            problem => {
                problems.insert(path.clone(), problem.to_string());
            }
        }
    });
    let mut config = loaded?.config;
    // A file written under the old 90-day floor is raised once, in place, with a journal note; a
    // lenient read (a hook) leaves the file alone.
    if let Some(from) = config.retention.raised_from {
        if !LENIENT.with(|cell| cell.get()) {
            let _ = migrate_retention(&path);
            // The file now states the floor; this process still says what it was raised from.
            config.retention.raised_from = Some(from);
        }
    }
    CACHE.with(|cache| cache.borrow_mut().insert(path, config.clone()));
    Ok(config)
}

/// Raise a written `evidence_days` below the floor to it, keeping every other line as the human
/// wrote it, and journal what was raised. False when the file no longer states a value below the floor
/// or cannot be edited safely.
fn migrate_retention(path: &Path) -> bool {
    let Ok(_guard) = util::locked(path, util::LOCK_TIMEOUT) else {
        return false;
    };
    let written = fs::read_to_string(path)
        .ok()
        .and_then(|text| toml_object(&text, ENGINEER_TABLES).ok())
        .and_then(|raw| {
            raw.get("retention")
                .and_then(|table| table.get("evidence_days"))
                .and_then(Value::as_i64)
        });
    let Some(days) = written.filter(|days| *days < EVIDENCE_FLOOR_DAYS) else {
        return false;
    };
    if set_value(
        path,
        "retention",
        "evidence_days",
        &Value::from(EVIDENCE_FLOOR_DAYS),
    )
    .is_err()
    {
        return false;
    }
    crate::journal::log(
        "retention.raised",
        None,
        vec![
            ("from", Value::from(days)),
            ("to", Value::from(EVIDENCE_FLOOR_DAYS)),
        ],
    );
    eprintln!(
        "harness: raised [retention] evidence_days from {days} to {EVIDENCE_FLOOR_DAYS} in {} \
         (three calendar months can last 92 days)",
        path.display()
    );
    true
}

/// The identity an engineer's file states, whoever this process is. Lenient: the roster lists an
/// engineer whose file has a problem elsewhere in it too.
pub fn identity_in(home: &Path) -> Result<Identity> {
    Ok(read_engineer(&paths::engineer_config_in(home), true)?
        .config
        .engineer)
}

/// The file as it is now, not as it was.
pub fn reload_engineer() -> Result<EngineerConfig> {
    forget();
    load_engineer()
}

pub fn engineer_exists() -> bool {
    paths::engineer_config().is_file()
}

struct Read {
    config: EngineerConfig,
    problem: String,
}

fn read_engineer(path: &Path, lenient: bool) -> Result<Read> {
    let mut raw = Map::new();
    let mut problem = String::new();
    if path.is_file() {
        let read = fs::read_to_string(path)
            .map_err(|error| HarnessError::new(error.to_string()))
            .and_then(|text| toml_object(&text, ENGINEER_TABLES));
        match read {
            Ok(found) => raw = found,
            Err(error) => {
                let why = format!("{}: {}", path.display(), error.message);
                if !lenient {
                    return Err(HarnessError::new(why));
                }
                problem = why;
            }
        }
    }
    let mut merged = serde_json::to_value(EngineerConfig::default())
        .map_err(|error| HarnessError::new(error.to_string()))?;
    deep_merge(&mut merged, &Value::Object(raw));
    let config: EngineerConfig = match serde_json::from_value(merged) {
        Ok(config) => config,
        Err(error) => {
            let why = format!("{}: {}", path.display(), error);
            if !lenient {
                return Err(HarnessError::new(why));
            }
            problem = why;
            EngineerConfig::default()
        }
    };
    Ok(Read {
        config: finish(config),
        problem,
    })
}

/// The defaults a file leaves alone: a name for an engineer that has none, and the retention floor.
fn finish(mut config: EngineerConfig) -> EngineerConfig {
    if config.engineer.id.is_empty() {
        let id = default_engineer_id(&config.engineer.name);
        config.engineer.id = id.clone();
        if config.engineer.name.is_empty() {
            config.engineer.name = id;
        }
    }
    if config.retention.evidence_days < EVIDENCE_FLOOR_DAYS {
        config.retention.raised_from = Some(config.retention.evidence_days);
        config.retention.evidence_days = EVIDENCE_FLOOR_DAYS;
    }
    config
}

/// ``<name or login>-<host>``: two engineers on one machine, or one name on two machines, stay apart.
pub fn default_engineer_id(name: &str) -> String {
    static NON_ALNUM: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let mut who = String::new();
    if !name.trim().is_empty() {
        // A short name ("Li", "Bo") is still a name; only one with no Latin letters gets a digest.
        let lower = name.to_lowercase();
        let dashed = NON_ALNUM
            .get_or_init(|| Regex::new(r"[^a-z0-9]+").expect("name pattern"))
            .replace_all(&lower, "-");
        let mut latin: String = dashed.trim_matches('-').chars().take(24).collect();
        while latin.ends_with('-') {
            latin.pop();
        }
        who = if latin.chars().count() >= 2 || (!latin.is_empty() && name.is_ascii()) {
            latin
        } else {
            util::slugify(name, 24)
        };
    }
    if who.is_empty() {
        who = login_name();
    }
    let mut host = hostname();
    if host.is_empty() {
        host = "host".to_string();
    }
    util::slugify(&format!("{}-{}", who, host), 48)
}

/// The operating system user this process runs as: `USER`/`LOGNAME`, else the password database
/// entry for this uid. Empty when neither says. What a `tty` approval or sign-off falls back to
/// when the engineer's own file names no one (#234).
pub fn os_user() -> String {
    for key in ["USER", "LOGNAME"] {
        if let Ok(name) = std::env::var(key) {
            let name = name.trim().to_string();
            if !name.is_empty() {
                return name;
            }
        }
    }
    from_passwd()
}

fn login_name() -> String {
    let name = os_user();
    if !name.is_empty() {
        return name;
    }
    "engineer".to_string()
}

fn from_passwd() -> String {
    // SAFETY: `entry` and `buffer` are ours and writable for the call; `found` is written by it.
    let from_passwd = unsafe {
        let mut entry: libc::passwd = std::mem::zeroed();
        let mut buffer = vec![0u8; 1024];
        let mut found = std::ptr::null_mut();
        let mut code;
        loop {
            code = libc::getpwuid_r(
                libc::getuid(),
                &mut entry,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut found,
            );
            if code != libc::ERANGE {
                break;
            }
            buffer.resize(buffer.len() * 2, 0);
        }
        if code == 0 && !found.is_null() && !entry.pw_name.is_null() {
            std::ffi::CStr::from_ptr(entry.pw_name)
                .to_string_lossy()
                .into_owned()
        } else {
            String::new()
        }
    };
    from_passwd
}

fn hostname() -> String {
    crate::machine::host_name()
}

/// `<repo>/.harness/project.toml` of one project, with every default filled in.
pub fn load_project(project: &Project) -> Result<ProjectConfig> {
    let path = project.config_path();
    let mut raw = Map::new();
    if path.is_file() {
        let text = fs::read_to_string(&path)
            .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
        raw = toml_object(&text, PROJECT_TABLES)
            .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error.message)))?;
    }
    let mut merged = serde_json::to_value(ProjectConfig::default())
        .map_err(|error| HarnessError::new(error.to_string()))?;
    deep_merge(&mut merged, &Value::Object(raw));
    let mut config: ProjectConfig = serde_json::from_value(merged)
        .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
    // State must stay inside the workspace: a handoff is only portable if its location is.
    let mut dir = config.state.dir.clone();
    if dir.is_empty() {
        dir = ".harness/tasks".to_string();
    }
    let escapes =
        Path::new(&dir).is_absolute() || dir.replace('\\', "/").split('/').any(|part| part == "..");
    if escapes {
        bail!(
            "{}: [state] dir must be a path inside the workspace",
            path.display()
        );
    }
    config.state.dir = dir.trim_start_matches('/').to_string();
    crate::remote::validate(&config.delivery)?;
    if let Some(policy) = &config.git_delivery {
        policy.validate()?;
        if config
            .dod
            .disable
            .iter()
            .any(|id| matches!(id.trim(), "committed" | "pushed"))
        {
            bail!("[git_delivery] cannot be combined with a disabled committed or pushed check");
        }
    }
    check_time(&path, &config.time)?;
    config.priority.ladder = neat_ladder(&path, &config.priority.ladder)?;
    Ok(config)
}

/// A TOML file as a JSON object. A settings table written as a plain value is an error.
fn toml_object(text: &str, tables: &[&str]) -> Result<Map<String, Value>> {
    let value: toml::Value =
        toml::from_str(text).map_err(|error| HarnessError::new(error.to_string()))?;
    let Value::Object(object) = toml_to_json(&value) else {
        unreachable!("a TOML document is a table")
    };
    for table in tables {
        if let Some(found) = object.get(*table) {
            if !found.is_object() {
                bail!("a settings table is written as a plain value (`{}`)", table);
            }
        }
    }
    Ok(object)
}

/// Any TOML document harness owns, as a JSON object (datetimes as strings); the error names the file.
pub fn parse_toml(path: &Path, text: &str) -> Result<Map<String, Value>> {
    let value: toml::Value = toml::from_str(text)
        .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
    match toml_to_json(&value) {
        Value::Object(object) => Ok(object),
        _ => bail!("{}: a TOML document is a table", path.display()),
    }
}

fn toml_to_json(value: &toml::Value) -> Value {
    match value {
        toml::Value::String(text) => Value::String(text.clone()),
        toml::Value::Integer(number) => Value::from(*number),
        toml::Value::Float(number) => Value::from(*number),
        toml::Value::Boolean(flag) => Value::Bool(*flag),
        toml::Value::Datetime(when) => Value::String(when.to_string()),
        toml::Value::Array(items) => Value::Array(items.iter().map(toml_to_json).collect()),
        toml::Value::Table(table) => Value::Object(
            table
                .iter()
                .map(|(key, item)| (key.to_string(), toml_to_json(item)))
                .collect(),
        ),
    }
}

/// Every key of `overlay` into `base`; a table on both sides is merged key by key, anything else replaced.
pub fn deep_merge(base: &mut Value, overlay: &Value) {
    match (base, overlay) {
        (Value::Object(base), Value::Object(overlay)) => {
            for (key, value) in overlay {
                match base.get_mut(key) {
                    Some(existing) if existing.is_object() && value.is_object() => {
                        deep_merge(existing, value)
                    }
                    _ => {
                        base.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (base, overlay) => *base = overlay.clone(),
    }
}

// --- writing --------------------------------------------------------------------------------------------

/// A value as TOML writes it: `true`, `90`, `"text"`, `["a", "b"]`.
pub fn toml_text(value: &Value) -> Result<String> {
    Ok(match value {
        Value::Bool(flag) => {
            if *flag {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
        Value::Number(number) => number.to_string(),
        Value::String(text) => {
            serde_json::to_string(text).map_err(|error| HarnessError::new(error.to_string()))?
        }
        Value::Array(items) => {
            let parts = items.iter().map(toml_text).collect::<Result<Vec<_>>>()?;
            format!("[{}]", parts.join(", "))
        }
        other => bail!("cannot write {} as TOML", other),
    })
}

/// A key as TOML writes it: bare when it can be, quoted when it holds a dot, a space or anything else.
pub fn toml_key(key: &str) -> String {
    static BARE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let bare = BARE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_-]+$").expect("bare key pattern"));
    if bare.is_match(key) {
        key.to_string()
    } else {
        serde_json::to_string(key).unwrap_or_else(|_| format!("\"{}\"", key))
    }
}

/// A new engineer's file.
pub fn engineer_toml(identity: &Identity) -> String {
    let value =
        |text: &str| toml_text(&Value::String(text.to_string())).expect("a string is always TOML");
    let focus = toml_text(&Value::Array(
        identity
            .focus
            .iter()
            .map(|f| Value::String(f.clone()))
            .collect(),
    ))
    .expect("a list is always TOML");
    [
        "# Who this engineer is. One harness home is one engineer.".to_string(),
        "# Edit freely; `harness whoami` shows the result, `harness doctor` checks it.".to_string(),
        String::new(),
        "[engineer]".to_string(),
        format!("id = {}", value(&identity.id)),
        format!("name = {}", value(&identity.name)),
        "# backend, frontend, fullstack, sre, qa, data, mobile, architect ... any role you can name".to_string(),
        format!("role = {}", value(if identity.role.is_empty() { "fullstack" } else { &identity.role })),
        "# founder, ic, owner, lead, field, cio or device: `harness engineer as` says what each changes".to_string(),
        format!("works_as = {}", value(&identity.works_as)),
        "# what this engineer is strongest at".to_string(),
        format!("focus = {}", focus),
        "# language for reports to people; empty follows the person".to_string(),
        format!("language = {}", value(&identity.language)),
        "# one line on how this engineer works".to_string(),
        format!("bio = {}", value(&identity.bio)),
        String::new(),
        "# Model tiers: the flagship thinks (design, review, hard debugging); the flash".to_string(),
        "# tier does (most execution). `harness route <role>` resolves a role to a tier.".to_string(),
        "[tiers.flagship]".to_string(),
        "agent = \"claude\"".to_string(),
        "model = \"opus\"".to_string(),
        String::new(),
        "[tiers.flash]".to_string(),
        "agent = \"claude\"".to_string(),
        "model = \"haiku\"".to_string(),
        String::new(),
        "# How to reach the human when the engineer is not in a foreground chat:".to_string(),
        "# the command receives one JSON event on stdin (see docs/configuration.md).".to_string(),
        "[notify]".to_string(),
        "command = \"\"".to_string(),
        String::new(),
        "# Verification evidence is kept at least 100 days; raise it if you need more.".to_string(),
        "[retention]".to_string(),
        "evidence_days = 100".to_string(),
        String::new(),
        "# Long-term memory: the files under memory/ always; an OpenViking server too when".to_string(),
        "# one is configured (backend = \"auto\" finds the `ov` CLI's config by itself).".to_string(),
        "[memory]".to_string(),
        "# auto | files | openviking".to_string(),
        "backend = \"auto\"".to_string(),
        String::new(),
        "# Task semantic recall — default Feishu search via lark-cli (docs/task-recall-bridge.md).".to_string(),
        "[task_recall]".to_string(),
        "provider = \"auto\"".to_string(),
        "suggest = \"harness task-recall bridge\"".to_string(),
        "index = \"harness task-recall bridge\"".to_string(),
        String::new(),
        "# Headless runners used by `harness delegate` and `harness drive`. The defaults start".to_string(),
        "# Claude Code and Codex in their own safe modes; add flags you have decided on, e.g.".to_string(),
        "# [runners.claude]".to_string(),
        "# extra = [\"--permission-mode\", \"acceptEdits\"]".to_string(),
        String::new(),
    ]
    .join("\n")
}

/// The check a new project file shows when nothing in the repository suggests one.
pub const EXAMPLE_CHECK: &str = "# [[dod.item]]\n# id = \"api-tests\"\n# text = \"Backend API tests pass\"\n# run = \"make test-api\"\n# when = [\"api/**\", \"server/**\"]";

/// A new project's file.
///
/// `checks` are the drafted items, as comments; empty is the example everybody gets.
pub fn project_toml(
    project_id: &str,
    name: &str,
    verify: &str,
    verify_reason: &str,
    checks: &str,
) -> String {
    let quoted =
        |text: &str| toml_text(&Value::String(text.to_string())).expect("a string is always TOML");
    [
        "# The project contract: what \"verified\" and \"done\" mean in this repository."
            .to_string(),
        "# Loaded by every engineer that works here; it can make an engineer stricter,".to_string(),
        "# never more permissive. An engineer remembers the contract it accepted: an edit"
            .to_string(),
        "# that loosens it (another verify command, a check removed or switched off) is"
            .to_string(),
        "# not in force until the human approves it.".to_string(),
        String::new(),
        "[project]".to_string(),
        format!("id = {}", quoted(project_id)),
        format!("name = {}", quoted(name)),
        String::new(),
        "[gates]".to_string(),
        format!(
            "# The one command that says this tree is good. {}",
            verify_reason
        ),
        format!("verify = {}", quoted(verify)),
        "timeout_minutes = 30".to_string(),
        String::new(),
        "# Extra Definition-of-Done items for every task in this repository.".to_string(),
        "# `when` limits an item to changes that touch matching paths.".to_string(),
        if checks.is_empty() {
            EXAMPLE_CHECK.to_string()
        } else {
            checks.to_string()
        },
        String::new(),
        "# The project's operations, one discoverable entry each: `harness tools`,".to_string(),
        "# `harness x <name>`. Name the scenario when an operation cannot be undone.".to_string(),
        "# [tools.deploy-staging]".to_string(),
        "# run = \"make deploy-staging\"".to_string(),
        "# about = \"Deploy the current commit to staging\"".to_string(),
        "#".to_string(),
        "# [tools.prod-migrate]".to_string(),
        "# run = \"make migrate-prod\"".to_string(),
        "# about = \"Apply pending migrations to production\"".to_string(),
        "# scenario = \"data-loss\"".to_string(),
        String::new(),
        "# Project-specific irreversible actions (added to the built-in scenarios).".to_string(),
        "# `command` is tried on each simple command of a line; `^` is its first word.".to_string(),
        "# [[auth.rule]]".to_string(),
        "# id = \"prod-ssh\"".to_string(),
        "# scenario = \"data-loss\"".to_string(),
        "# command = '^ssh\\s+(?:\\S+@)?prod-'".to_string(),
        "# scope = \"prod\"".to_string(),
        String::new(),
    ]
    .join("\n")
}

/// Set `key` in `[table]` of a TOML file, keeping every other line as the human wrote it.
///
/// The editing itself lives in [`crate::toml_edit`], where the TOML text shapes live too.
pub fn set_value(path: &Path, table: &str, key: &str, value: &Value) -> Result<()> {
    crate::toml_edit::set_value(path, table, key, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn new_local_features_start_enabled_and_explicit_choices_round_trip() {
        // A dry run suppresses delivery, advisory mode relaxes enforcement,
        // and mandatory recommendations add a new project gate.
        fn check(path: &str, value: &Value) {
            match value {
                Value::Object(keys) => {
                    for (key, child) in keys {
                        check(&format!("{path}.{key}"), child);
                    }
                }
                Value::Array(items) => {
                    for item in items {
                        check(path, item);
                    }
                }
                Value::Bool(false) => assert!(
                    matches!(
                        path,
                        "engineer.archive.lark.dry_run"
                            | "engineer.report.advisory_reply_style"
                            | "project.gates.require_block_recommendation"
                    ),
                    "{path} defaults off. Enable the feature or explain its prerequisite here."
                ),
                _ => {}
            }
        }
        let mut e = EngineerConfig::default();
        let mut p = ProjectConfig::default();
        check("engineer", &serde_json::to_value(&e).unwrap());
        check("project", &serde_json::to_value(&p).unwrap());
        // Defaults omitted on serialization must not swallow explicit false.
        assert!(e.memory.auto && p.planning.enabled && p.audit.on);
        e.memory.auto = false;
        p.planning.enabled = false;
        p.audit.on = false;
        let e: EngineerConfig = serde_json::from_value(serde_json::to_value(e).unwrap()).unwrap();
        let p: ProjectConfig = serde_json::from_value(serde_json::to_value(p).unwrap()).unwrap();
        assert!(!e.memory.auto && !p.planning.enabled && !p.audit.on);
    }

    #[test]
    fn the_defaults_describe_one_working_engineer() {
        let config = EngineerConfig::default();
        assert_eq!(config.tiers["flagship"].model, "opus");
        assert_eq!(config.roles["coder"], "flash");
        assert_eq!(config.runners["claude"].command[0], "claude");
        assert_eq!(config.auth.auto_after, 3);
        assert_eq!(config.stop.max_blocks_same_gaps, 10);
        assert_eq!(config.stop.max_blocks_per_turn, 12);
        assert_eq!(config.retention.evidence_days, EVIDENCE_FLOOR_DAYS);
        let project = ProjectConfig::default();
        assert_eq!(project.state.dir, ".harness/tasks");
        assert!(project.gates.verify.is_empty());
    }

    #[test]
    fn a_table_written_in_part_keeps_the_defaults_it_does_not_name() {
        let scratch = util::TempDir::new("config-").unwrap();
        let path = scratch.path().join("engineer.toml");
        write(&path, "[engineer]\nname = \"Ada Lovelace\"\n\n[tiers.flash]\nmodel = \"gemini-flash\"\n\n[auth]\nauto_after = 5\n");
        let mut merged = serde_json::to_value(EngineerConfig::default()).unwrap();
        let raw = toml_object(&fs::read_to_string(&path).unwrap(), ENGINEER_TABLES).unwrap();
        deep_merge(&mut merged, &Value::Object(raw));
        let config: EngineerConfig = serde_json::from_value(merged).unwrap();
        let config = finish(config);
        assert_eq!(config.engineer.name, "Ada Lovelace");
        assert!(config.engineer.id.starts_with("ada-lovelace-"));
        assert_eq!(config.tiers.len(), 2, "flagship is still there");
        assert_eq!(config.tiers["flash"].model, "gemini-flash");
        assert_eq!(config.tiers["flash"].agent, "claude");
        assert_eq!(config.auth.auto_after, 5);
        assert_eq!(config.auth.chat_approval, true);
    }

    #[test]
    fn a_settings_table_written_as_a_value_and_a_lower_floor_are_both_caught() {
        let scratch = util::TempDir::new("config-").unwrap();
        let path = scratch.path().join("engineer.toml");
        write(&path, "stop = false\n");
        let error = toml_object(&fs::read_to_string(&path).unwrap(), ENGINEER_TABLES).unwrap_err();
        assert!(
            error
                .message
                .contains("a settings table is written as a plain value (`stop`)"),
            "{}",
            error.message
        );
        write(&path, "[retention]\nevidence_days = 7\n");
        let mut merged = serde_json::to_value(EngineerConfig::default()).unwrap();
        let raw = toml_object(&fs::read_to_string(&path).unwrap(), ENGINEER_TABLES).unwrap();
        deep_merge(&mut merged, &Value::Object(raw));
        assert_eq!(
            finish(serde_json::from_value(merged).unwrap())
                .retention
                .evidence_days,
            EVIDENCE_FLOOR_DAYS
        );
        write(&path, "[auth]\nauto_after = \"three\"\n");
        assert!(toml_object(&fs::read_to_string(&path).unwrap(), ENGINEER_TABLES).is_ok());
        let mut merged = serde_json::to_value(EngineerConfig::default()).unwrap();
        let raw = toml_object(&fs::read_to_string(&path).unwrap(), ENGINEER_TABLES).unwrap();
        deep_merge(&mut merged, &Value::Object(raw));
        assert!(
            serde_json::from_value::<EngineerConfig>(merged).is_err(),
            "a word where a number belongs does not load"
        );
    }

    #[test]
    fn a_short_or_non_latin_name_still_names_the_engineer() {
        assert!(default_engineer_id("Li").contains('-'));
        assert!(default_engineer_id("Bo").contains('-'));
        assert!(default_engineer_id("张三").len() > 7);
        assert!(default_engineer_id("").contains('-'));
        assert_eq!(
            default_engineer_id("Ada Lovelace"),
            util::slugify(&format!("ada-lovelace-{}", hostname()), 48)
        );
    }

    #[test]
    fn the_templates_are_valid_toml() {
        let identity = Identity {
            id: "ada-x".to_string(),
            name: "Ada".to_string(),
            focus: vec!["api".to_string(), "a \"quoted\" focus".to_string()],
            ..Identity::default()
        };
        let text = engineer_toml(&identity);
        toml::from_str::<toml::Value>(&text).expect("engineer.toml template");
        assert!(text.contains("focus = [\"api\", \"a \\\"quoted\\\" focus\"]"));
        assert!(text.contains("acceptEdits"));
        let text = project_toml(
            "danceiny-harness",
            "harness",
            "make verify",
            "It is the gate.",
            "",
        );
        let value: toml::Value = toml::from_str(&text).expect("project.toml template");
        assert_eq!(value["gates"]["verify"].as_str(), Some("make verify"));
        assert!(text.contains("prod-ssh"));
    }

    #[test]
    fn the_priority_ladder_defaults_and_a_project_can_set_its_own() {
        let scratch = util::TempDir::new("config-").unwrap();
        let repo = scratch.path().join("repo");
        // No [priority] section: the default ladder, highest class first.
        write(
            &repo.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n",
        );
        let config = load_project(&Project::new(&repo)).unwrap();
        assert_eq!(
            config.priority.ladder,
            vec!["incident", "exposure", "gate", "hygiene"]
        );
        assert_eq!(ProjectConfig::default().priority.ladder.len(), 4);
        // A project states its own ladder; classes are trimmed and lowercased, order kept.
        write(
            &repo.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n\n[priority]\nladder = [\"Blocker\", \"bug\", \"nitty\"]\n",
        );
        let config = load_project(&Project::new(&repo)).unwrap();
        assert_eq!(config.priority.ladder, vec!["blocker", "bug", "nitty"]);
        // A ladder with an empty class, a repeated class or no class at all is refused, naming the file.
        for bad in [
            "[priority]\nladder = []\n",
            "[priority]\nladder = [\"bug\", \"bug\"]\n",
            "[priority]\nladder = [\"bug\", \"\"]\n",
            "[priority]\nladder = [\"two words\"]\n",
        ] {
            write(
                &repo.join(".harness/project.toml"),
                &format!("[project]\nid = \"demo\"\n\n{}", bad),
            );
            let error = load_project(&Project::new(&repo)).unwrap_err();
            assert!(
                error.message.contains("[priority] ladder"),
                "{bad}: {}",
                error.message
            );
        }
        // A table written as a plain value is still caught by the settings-table check.
        write(
            &repo.join(".harness/project.toml"),
            "priority = \"incident\"\n",
        );
        assert!(load_project(&Project::new(&repo)).is_err());
        // A project file written before [priority] existed loads with the default ladder.
        write(
            &repo.join(".harness/project.toml"),
            "[project]\nid = \"old\"\n\n[gates]\nverify = \"make verify\"\n",
        );
        let config = load_project(&Project::new(&repo)).unwrap();
        assert_eq!(config.priority.ladder, default_priority_ladder());
        assert_eq!(config.gates.verify, "make verify");
    }

    #[test]
    fn project_state_must_stay_inside_the_workspace() {
        let scratch = util::TempDir::new("config-").unwrap();
        let repo = scratch.path().join("repo");
        write(
            &repo.join(".harness/project.toml"),
            "[state]\ndir = \"/etc\"\n",
        );
        assert!(load_project(&Project::new(&repo)).is_err());
        write(
            &repo.join(".harness/project.toml"),
            "[state]\ndir = \"../elsewhere/tasks\"\n",
        );
        assert!(load_project(&Project::new(&repo)).is_err());
        write(&repo.join(".harness/project.toml"), "[state]\ndir = \"notes/tasks\"\n\n[[dod.item]]\nid = \"lint\"\ntext = \"Lint passes\"\nrun = \"make lint\"\nwhen = [\"api/**\"]\n");
        let config = load_project(&Project::new(&repo)).unwrap();
        assert_eq!(config.state.dir, "notes/tasks");
        assert_eq!(config.dod.item.len(), 1);
        assert_eq!(config.dod.item[0].when, vec!["api/**".to_string()]);
        assert_eq!(config.gates.timeout_minutes, 30);
    }

    #[test]
    fn lenient_reads_report_instead_of_failing() {
        let scratch = util::TempDir::new("config-").unwrap();
        let path = scratch.path().join("engineer.toml");
        write(&path, "[engineer\n");
        assert!(read_engineer(&path, false).is_err());
        let lenient = read_engineer(&path, true).unwrap();
        assert!(lenient.problem.contains("engineer.toml"));
        assert_eq!(lenient.config, finish(EngineerConfig::default()));
        assert!(!lenient.config.engineer.id.is_empty());
        write(&path, "[auth]\nauto_after = \"three\"\n");
        assert!(read_engineer(&path, false).is_err());
        assert!(read_engineer(&path, true)
            .unwrap()
            .problem
            .contains("engineer.toml"));
        fs::remove_file(&path).unwrap();
        assert!(read_engineer(&path, false).unwrap().problem.is_empty());
    }

    #[test]
    fn the_retention_floor_is_one_hundred_days_and_a_written_ninety_is_raised() {
        assert_eq!(EVIDENCE_FLOOR_DAYS, 100);
        let scratch = util::TempDir::new("config-floor-").unwrap();
        let path = scratch.path().join("engineer.toml");
        write(&path, "[retention]\nevidence_days = 90\n");
        let mut merged = serde_json::to_value(EngineerConfig::default()).unwrap();
        let raw = toml_object(&fs::read_to_string(&path).unwrap(), ENGINEER_TABLES).unwrap();
        deep_merge(&mut merged, &Value::Object(raw));
        let raised = finish(serde_json::from_value(merged).unwrap());
        assert_eq!(raised.retention.evidence_days, EVIDENCE_FLOOR_DAYS);
        assert_eq!(raised.retention.raised_from, Some(90));
        // A value already at or above the floor is kept as written and not marked as raised.
        for days in [100, 365] {
            write(&path, &format!("[retention]\nevidence_days = {days}\n"));
            let mut merged = serde_json::to_value(EngineerConfig::default()).unwrap();
            let raw = toml_object(&fs::read_to_string(&path).unwrap(), ENGINEER_TABLES).unwrap();
            deep_merge(&mut merged, &Value::Object(raw));
            let kept = finish(serde_json::from_value(merged).unwrap());
            assert_eq!(kept.retention.evidence_days, days);
            assert_eq!(kept.retention.raised_from, None);
        }
    }

    #[test]
    fn loading_an_engineer_file_raises_a_written_ninety_in_place_and_journals_it() {
        let _home = crate::testutil::Home::new("config-raise-");
        let path = paths::engineer_config();
        write(
            &path,
            "# keep this comment\n[engineer]\nid = \"ada\"\n\n[retention]\n# raise it if you need more\nevidence_days = 90\n",
        );
        forget();
        let config = load_engineer().unwrap();
        assert_eq!(config.retention.evidence_days, EVIDENCE_FLOOR_DAYS);
        assert_eq!(config.retention.raised_from, Some(90));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("evidence_days = 100"), "{text}");
        assert!(!text.contains("evidence_days = 90"), "{text}");
        assert!(
            text.contains("# keep this comment") && text.contains("# raise it if you need more"),
            "{text}"
        );
        let logged = crate::journal::tail(10, &["retention.raised"], "");
        assert_eq!(logged.len(), 1, "{logged:?}");
        assert_eq!(logged[0]["from"], 90);
        assert_eq!(logged[0]["to"], 100);
        // Read again: the file is now at the floor, so nothing is raised or journaled a second time.
        forget();
        let again = load_engineer().unwrap();
        assert_eq!(again.retention.evidence_days, EVIDENCE_FLOOR_DAYS);
        assert_eq!(again.retention.raised_from, None);
        assert_eq!(crate::journal::tail(10, &["retention.raised"], "").len(), 1);
    }

    #[test]
    fn a_lenient_read_does_not_rewrite_a_low_retention() {
        let _home = crate::testutil::Home::new("config-raise-lenient-");
        let path = paths::engineer_config();
        write(
            &path,
            "[engineer]\nid = \"ada\"\n\n[retention]\nevidence_days = 90\n",
        );
        forget();
        let previous = lenient(true);
        let config = load_engineer().unwrap();
        lenient(previous);
        assert_eq!(config.retention.evidence_days, EVIDENCE_FLOOR_DAYS);
        assert_eq!(config.retention.raised_from, Some(90));
        assert!(fs::read_to_string(&path)
            .unwrap()
            .contains("evidence_days = 90"));
        assert!(crate::journal::tail(10, &["retention.raised"], "").is_empty());
    }

    #[test]
    fn a_project_lists_declared_artifact_paths_under_evidence() {
        let scratch = util::TempDir::new("config-artifacts-").unwrap();
        let repo = scratch.path().join("repo");
        write(
            &repo.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n\n[evidence]\nartifacts = [\"dist/**\", \"!dist/tmp/**\", \"reports/report.html\"]\n",
        );
        let config = load_project(&Project::new(&repo)).unwrap();
        assert_eq!(
            config.evidence.artifacts,
            vec![
                "dist/**".to_string(),
                "!dist/tmp/**".to_string(),
                "reports/report.html".to_string()
            ]
        );
        // A project file written before [evidence] existed loads with none declared.
        write(
            &repo.join(".harness/project.toml"),
            "[project]\nid = \"old\"\n",
        );
        assert!(load_project(&Project::new(&repo))
            .unwrap()
            .evidence
            .artifacts
            .is_empty());
        // Written as a plain value, the settings-table check catches it.
        write(
            &repo.join(".harness/project.toml"),
            "evidence = \"dist/**\"\n",
        );
        assert!(load_project(&Project::new(&repo)).is_err());
    }
}
