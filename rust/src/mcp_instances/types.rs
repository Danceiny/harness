//! Shared shapes for MCP instance inspection and reclamation.

use serde::{Deserialize, Serialize};

/// One row of the process table, as far as this module cares.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProcRow {
    pub pid: u32,
    pub ppid: u32,
    pub pgid: u32,
    pub uid: u32,
    pub state: String,
    /// The same token leases store: `tick N` on Linux, `lstart` on macOS.
    pub started: String,
    pub cpu_percent: f64,
    pub rss_kib: u64,
    /// Basename of the first command word.
    pub name: String,
    /// The command line as the system printed it (never shown without redaction).
    pub command: String,
    /// Words of the command line; exact argv where the system tells it.
    pub words: Vec<String>,
}

/// Where a process's parent is, as last observed or as recorded at launch.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParentView {
    /// The parent's pid: the recorded launch parent when there is a receipt, else the live ppid.
    pub pid: u32,
    pub name: String,
    pub started: String,
    /// A live parent (not a reaper, and matching the recorded start when there is a receipt).
    pub alive: bool,
    /// The parent came from a receipt's launch record.
    pub recorded: bool,
    /// The parent pid the process table currently shows.
    pub current_pid: u32,
    pub current_name: String,
}

/// A lease naming the pid, and whether it still holds it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LeaseView {
    pub id: String,
    /// The lease holds a live process with this exact start and is not due.
    pub held: bool,
    /// Why the lease is due, when it is.
    pub over: Option<String>,
    pub expires: String,
    pub task: String,
    pub auto: bool,
    pub session: String,
}

/// Which harness record lets it reclaim a managed orphan: its launch receipt or a due lease.
#[derive(Debug, Clone, PartialEq)]
pub enum Via {
    Receipt(String),
    Lease(String),
}

impl Via {
    pub fn kind(&self) -> &'static str {
        match self {
            Via::Receipt(_) => "receipt",
            Via::Lease(_) => "lease",
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Via::Receipt(id) | Via::Lease(id) => id,
        }
    }
}

/// What the stdio descriptors say about one server.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StdioInfo {
    /// Both stdin and stdout peers are held by at least one live process.
    pub connected: bool,
    /// The stdio endpoints could be resolved (a Linux socket end that /proc does not link is not).
    pub proven: bool,
    /// Live processes holding the peer ends of stdin/stdout (the server itself excluded).
    pub holders: Vec<u32>,
    /// More than one live process holds the peer ends: shared.
    pub shared: bool,
    pub detail: String,
}

/// One server launched through `harness mcp relay`: the ownership receipt.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Receipt {
    pub schema: String,
    pub id: String,
    pub service: String,
    pub pid: u32,
    /// Start token of the pid, as leases store it; a reused pid never matches.
    pub started: String,
    pub parent_pid: u32,
    pub parent_started: String,
    pub parent_name: String,
    pub session: String,
    /// The command line as shown: already redacted.
    pub command: String,
    pub argv: Vec<String>,
    pub cwd: String,
    pub created: String,
}
