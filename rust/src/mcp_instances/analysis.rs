//! Pure judgement over one observed MCP stdio instance (#637): who owns it, what its resource use
//! is, and whether harness can add up the evidence to reclaim it. No process is started or stopped
//! here; every fact comes from the caller's snapshot.

use chrono::TimeDelta;
use serde_json::{json, Value};

use super::types::{LeaseView, ParentView, ProcRow, Receipt, StdioInfo, Via};
use crate::util::{self, Moment};

/// Versioned shape of `harness resource mcp --json` (the same string `snapshot::RESOURCE_MCP` holds).
pub const SCHEMA: &str = crate::snapshot::RESOURCE_MCP;
/// One launch receipt written by `harness mcp relay`.
pub const RECEIPT_SCHEMA: &str = "harness.mcp.receipt/v1";
/// How long an orphaned instance managed by harness must be observed before `--apply` reclaims it.
pub const DEFAULT_GRACE: &str = "10m";

// --- recognition of an MCP service command line ------------------------------------------------

/// The program a command line actually runs, unwrapping `env`, interpreters and shell scripts.
/// `None` for a shell running `-c`: that is a wrapper, and its child is the server if there is one.
pub fn command_target(words: &[String]) -> Option<String> {
    let mut words = words;
    for _ in 0..4 {
        let first = words.first()?.as_str();
        if first.is_empty() {
            return None;
        }
        let base = strip_path(first);
        let lower = base.to_ascii_lowercase();
        if lower == "env" {
            let mut i = 1;
            while i < words.len()
                && (words[i].starts_with('-')
                    || (words[i].contains('=') && !words[i].contains('/')))
            {
                i += 1;
            }
            if i >= words.len() {
                return None;
            }
            words = &words[i..];
            continue;
        }
        if is_shell(&lower) {
            let mut i = 1;
            while i < words.len() && words[i].starts_with('-') {
                if words[i] == "-c" {
                    return None;
                }
                i += 1;
            }
            if i < words.len() {
                let script = words[i].as_str();
                if script.starts_with('-') {
                    return None;
                }
                return Some(strip_script_ext(strip_path(script)));
            }
            return Some(lower);
        }
        if is_python(&lower)
            || matches!(
                lower.as_str(),
                "node" | "nodejs" | "ruby" | "perl" | "bun" | "deno"
            )
        {
            let mut i = 1;
            while i < words.len() && words[i].starts_with('-') {
                if words[i] == "-m" && i + 1 < words.len() {
                    let module = words[i + 1].rsplit('.').next().unwrap_or(&words[i + 1]);
                    return Some(module.to_ascii_lowercase());
                }
                i += 1;
            }
            if i < words.len() {
                return Some(strip_script_ext(strip_path(&words[i])));
            }
            return Some(lower);
        }
        if lower == "go" && words.get(1).map(String::as_str) == Some("run") {
            let mut i = 2;
            while i < words.len() && words[i].starts_with('-') {
                i += 1;
            }
            if i < words.len() {
                return Some(strip_script_ext(strip_path(&words[i])));
            }
            return Some(lower);
        }
        return Some(strip_script_ext(base));
    }
    None
}

fn strip_path(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

fn strip_script_ext(word: &str) -> String {
    for ext in [".py", ".js", ".mjs", ".cjs", ".ts", ".rb", ".pl", ".sh"] {
        if let Some(stem) = word.strip_suffix(ext) {
            if !stem.is_empty() {
                return stem.to_string();
            }
        }
    }
    word.to_string()
}

fn is_shell(lower: &str) -> bool {
    matches!(
        lower,
        "sh" | "bash" | "zsh" | "dash" | "ash" | "ksh" | "fish" | "mksh" | "tcsh" | "csh"
    )
}

fn is_python(lower: &str) -> bool {
    lower
        .strip_prefix("python")
        .is_some_and(|rest| rest.is_empty() || rest.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// A word that marks a command line as speaking MCP: `mcp`, `mcp-server`, `mcp_server`, a path
/// component named exactly `mcp`, or a program named `mcp-...`/`...-mcp`. `McpService` and
/// `mcp_proto` are not. A command line is an MCP invocation when the service name itself is one or
/// any argument after the program is one (a server file under `mcp/`, an `mcp` subcommand).
pub fn is_mcp_word(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    if matches!(lower.as_str(), "mcp" | "mcp-server" | "mcp_server") {
        return true;
    }
    if lower.starts_with("mcp-server")
        || lower.starts_with("mcp_server")
        || lower.ends_with("-mcp")
        || lower.ends_with("_mcp")
    {
        return true;
    }
    word.split('/').any(|part| part.eq_ignore_ascii_case("mcp"))
}

pub fn is_mcp_invocation(words: &[String], service: &str) -> bool {
    is_mcp_word(service) || words.iter().skip(1).any(|word| is_mcp_word(word))
}

/// `harness` runs many commands whose arguments mention `mcp`; only `harness mcp serve` is an MCP
/// server. Any other harness invocation is never taken for one.
pub fn excluded_harness_invocation(words: &[String]) -> bool {
    let Some(first) = words.first() else {
        return true;
    };
    if strip_path(first) != "harness" {
        return false;
    }
    !(words.get(1).map(String::as_str) == Some("mcp")
        && words.get(2).map(String::as_str) == Some("serve"))
}

/// Collapse runs of whitespace in a start token: macOS `ps lstart` pads a single-digit day with
/// two spaces (`Wed Dec  3 ...`) while other readings join the five words with one. Comparing two
/// normalized tokens is exact, and a real reused pid still has a different token.
pub fn norm_start(started: &str) -> String {
    started.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The service name for a lease/receipt when none was recorded: the program's base name.
pub fn service_name(words: &[String]) -> String {
    command_target(words)
        .or_else(|| words.first().map(|word| strip_script_ext(strip_path(word))))
        .unwrap_or_default()
}

// --- ownership, liveness and the assessment ----------------------------------------------------

/// What a process table snapshot says, computed purely so tests can build the facts directly.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub proc: ProcRow,
    pub parent: ParentView,
    pub stdio: Option<StdioInfo>,
    /// `Some` when a lease naming this pid with this start exists but could not be checked.
    pub lease_unknown: bool,
    /// Other live processes in the same process group: a leader with members is a group that
    /// may share work, not a lone orphaned server (clients often spawn each server as its own
    /// group leader, pgid == pid, with no members).
    pub group_mates: Vec<u32>,
}

#[allow(clippy::too_many_arguments)]
pub fn assess(
    facts: &Facts,
    receipt: Option<&Receipt>,
    leases: &[LeaseView],
    orphan_since: Option<Moment>,
    now: Moment,
    grace: TimeDelta,
) -> Assessment {
    let proc = &facts.proc;
    let parent = &facts.parent;
    let managed = receipt.is_some() || !leases.is_empty();
    let ownership = if managed { "harness" } else { "external" };
    let mut evidence = Vec::new();
    evidence.push(format!(
        "identity: pid {} started {} (a reused pid with another start never matches)",
        proc.pid, proc.started
    ));
    if parent.alive {
        evidence.push(format!(
            "parent {} pid {} is alive (start {})",
            parent.name,
            parent.pid,
            if parent.started.is_empty() {
                "unknown"
            } else {
                &parent.started
            }
        ));
    } else if parent.recorded {
        evidence.push(format!(
            "recorded parent {} pid {} (start {}) is gone; now parented by {} pid {}",
            parent.name, parent.pid, parent.started, parent.current_name, parent.current_pid
        ));
    } else if parent.current_pid <= 1 || is_reaper(&parent.current_name) {
        evidence.push(format!(
            "parent is gone: reparented to {} pid {}",
            parent.current_name, parent.current_pid
        ));
    } else {
        evidence.push(format!(
            "parent pid {} is gone (not in the process table)",
            parent.current_pid
        ));
    }
    if let Some(receipt) = receipt {
        let mut line = format!(
            "receipt {}: launched through `harness mcp relay` at {}",
            receipt.id, receipt.created
        );
        if !receipt.session.is_empty() {
            line.push_str(&format!(", session {}", receipt.session));
        }
        if !receipt.command.is_empty() {
            line.push_str(&format!(
                ", argv: {}",
                util::one_line(&receipt.command, 160)
            ));
        }
        evidence.push(line);
    }
    for lease in leases {
        if lease.held {
            evidence.push(format!(
                "lease {} holds this process (task {}, expires {}, {}, session {})",
                lease.id,
                if lease.task.is_empty() {
                    "-"
                } else {
                    &lease.task
                },
                lease.expires,
                if lease.auto {
                    "registered by a hook"
                } else {
                    "registered by hand"
                },
                lease.session
            ));
        } else if let Some(why) = &lease.over {
            evidence.push(format!("lease {} is due: {}", lease.id, why));
        }
    }
    if facts.lease_unknown {
        evidence.push(
            "a lease names this pid, but whether its process still runs could not be read"
                .to_string(),
        );
    }
    match &facts.stdio {
        Some(stdio) => evidence.push(stdio.detail.clone()),
        None => evidence.push(
            "stdio connections were not checked (lsof did not answer): treated as unknown"
                .to_string(),
        ),
    }
    if proc.pgid == proc.pid && !facts.group_mates.is_empty() {
        evidence.push(format!(
            "leads a process group with live member(s) {} (pgid {}): shared while they live",
            join_pids(&facts.group_mates),
            proc.pgid
        ));
    } else if proc.pgid == proc.pid {
        evidence.push(format!(
            "leads its own process group (pgid {}) with no other live member: a lone server, not shared",
            proc.pgid
        ));
    }
    if !managed {
        evidence.push(
            "no receipt or lease names this pid with its start: external ownership".to_string(),
        );
    }

    let grace_text = util::human_delta(grace);
    let leaders_detached = proc.pgid == proc.pid && !parent.alive && !facts.group_mates.is_empty();
    let shared_by_stdio = facts.stdio.as_ref().is_some_and(|one| one.shared);
    let live_holders: Vec<u32> = facts
        .stdio
        .as_ref()
        .map(|one| one.holders.clone())
        .unwrap_or_default();
    let active_lease: Vec<&LeaseView> = leases.iter().filter(|lease| lease.held).collect();
    let due_leases: Vec<&LeaseView> = leases.iter().filter(|lease| !lease.held).collect();
    let via_for = |due: &[&LeaseView], receipt: Option<&Receipt>| -> Option<Via> {
        if let Some(lease) = due.first() {
            Some(Via::Lease(lease.id.clone()))
        } else {
            receipt.map(|receipt| Via::Receipt(receipt.id.clone()))
        }
    };

    if shared_by_stdio || leaders_detached {
        let reason = if leaders_detached {
            format!(
                "detached: leads a process group with live member(s) {} after its parent is gone; it may serve others, so it is shared and never reclaimed",
                join_pids(&facts.group_mates)
            )
        } else {
            format!(
                "shared: stdio peers are held by {} live processes ({}); never reclaimed",
                live_holders.len(),
                join_pids(&live_holders)
            )
        };
        return Assessment {
            ownership,
            state: "shared",
            eligible: false,
            reclaimable: false,
            reclaim_after: None,
            via: None,
            reason,
            evidence,
        };
    }
    if facts.lease_unknown {
        return Assessment {
            ownership: if managed { "harness" } else { "unknown" },
            state: "unknown",
            eligible: false,
            reclaimable: false,
            reclaim_after: None,
            via: None,
            reason: "cannot tell whether the lease for this pid still holds it: the process table would not answer, so the instance is left alone".to_string(),
            evidence,
        };
    }
    if parent.alive {
        let idle = facts
            .stdio
            .as_ref()
            .is_some_and(|one| one.proven && !one.connected && one.holders.is_empty());
        let (state, reason) = if idle {
            (
                "idle",
                format!(
                    "parent {} pid {} is alive, but no live process holds its stdio peers (the connection was closed); left alone while the parent lives",
                    parent.name, parent.pid
                ),
            )
        } else {
            (
                "active",
                format!(
                    "serving its live parent {} pid {}; active instances are never reclaimed",
                    parent.name, parent.pid
                ),
            )
        };
        return Assessment {
            ownership,
            state,
            eligible: false,
            reclaimable: false,
            reclaim_after: None,
            via: None,
            reason,
            evidence,
        };
    }
    if !live_holders.is_empty() {
        return Assessment {
            ownership,
            state: "active",
            eligible: false,
            reclaimable: false,
            reclaim_after: None,
            via: None,
            reason: format!(
                "parent is gone, but its stdio peers are still held by live process(es) {}: a consumer may still be using it, so it is left alone",
                join_pids(&live_holders)
            ),
            evidence,
        };
    }
    // From here the parent is gone and no live process holds its stdio. Without a proven stdio
    // reading, the orphan evidence is not established: treat as unknown and leave it alone.
    let proven = facts.stdio.as_ref().is_some_and(|one| one.proven);
    if !proven {
        return Assessment {
            ownership: if managed { "harness" } else { "external" },
            state: "unknown",
            eligible: false,
            reclaimable: false,
            reclaim_after: None,
            via: None,
            reason: "parent is gone, but stdio could not be proven closed (lsof did not answer, or socket ends cannot be linked): unknown ownership state, so it is left alone".to_string(),
            evidence,
        };
    }
    if !managed {
        return Assessment {
            ownership: "external",
            state: "orphan",
            eligible: false,
            reclaimable: false,
            reclaim_after: None,
            via: None,
            reason: format!(
                "orphaned, but external (no harness receipt or lease): diagnose only, harness never stops it. Stop it yourself with `kill {}` or restart its client; launch through `harness mcp relay -- <server>` to let harness track future orphans",
                proc.pid
            ),
            evidence,
        };
    }
    if !active_lease.is_empty() {
        return Assessment {
            ownership: "harness",
            state: "orphan",
            eligible: false,
            reclaimable: false,
            reclaim_after: None,
            via: None,
            reason: format!(
                "orphaned, but held by active lease {}: not reclaimed while the lease holds",
                active_lease
                    .iter()
                    .map(|lease| lease.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            evidence,
        };
    }
    let via = via_for(&due_leases, receipt);
    let mut managed_by = Vec::new();
    if let Some(receipt) = receipt {
        managed_by.push(format!("receipt {}", receipt.id));
    }
    if !due_leases.is_empty() {
        managed_by.push(format!(
            "due lease {}",
            due_leases
                .iter()
                .map(|lease| lease.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let managed_by = managed_by.join(" and ");
    match orphan_since {
        None => Assessment {
            ownership: "harness",
            state: "orphan",
            eligible: true,
            reclaimable: false,
            reclaim_after: None,
            via,
            reason: format!(
                "orphaned and managed by harness ({managed_by}); its {grace_text} grace period has not started: `harness resource mcp --apply` records its first observation"
            ),
            evidence,
        },
        Some(since) => {
            let age = now - since;
            let after = since + grace;
            if age >= grace {
                Assessment {
                    ownership: "harness",
                    state: "orphan",
                    eligible: true,
                    reclaimable: true,
                    reclaim_after: Some(after),
                    via,
                    reason: format!(
                        "orphaned for {} (grace {grace_text}) and managed by harness ({managed_by}): reclaimable now",
                        util::human_delta(age)
                    ),
                    evidence,
                }
            } else {
                Assessment {
                    ownership: "harness",
                    state: "orphan",
                    eligible: true,
                    reclaimable: false,
                    reclaim_after: Some(after),
                    via,
                    reason: format!(
                        "orphaned for {} (within the {grace_text} grace period) and managed by harness ({managed_by}): reclaimable after {}",
                        util::human_delta(age),
                        util::iso(after)
                    ),
                    evidence,
                }
            }
        }
    }
}

fn is_reaper(name: &str) -> bool {
    let base = strip_path(name).to_ascii_lowercase();
    [
        "systemd",
        "init",
        "launchd",
        "tini",
        "dumb-init",
        "docker-init",
    ]
    .contains(&base.as_str())
}

fn join_pids(pids: &[u32]) -> String {
    pids.iter()
        .map(|pid| pid.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The judgement about one live instance, with the evidence it rests on.
#[derive(Debug, Clone, PartialEq)]
pub struct Assessment {
    /// `harness`: a matching receipt or lease proves harness launched or registered it; else external.
    pub ownership: &'static str,
    /// active | idle | shared | orphan | unknown
    pub state: &'static str,
    /// Managed orphan with no live parent, no stdio holder, not shared, and no active lease hold:
    /// reclaimable once the grace period has passed.
    pub eligible: bool,
    /// Eligible and the grace period has passed, so `--apply` reclaims it now.
    pub reclaimable: bool,
    pub reclaim_after: Option<Moment>,
    pub via: Option<Via>,
    pub reason: String,
    pub evidence: Vec<String>,
}

/// The document `harness resource mcp --json` prints.
pub fn json_document(
    service_filter: &str,
    grace: &str,
    applied: bool,
    rows: &[Value],
    groups: &[Value],
    stale: &[Value],
    notes: &[String],
    applied_out: &Applied,
    receipts_total: usize,
) -> Value {
    let rss: u64 = rows
        .iter()
        .map(|row| row["rss_kib"].as_u64().unwrap_or(0))
        .sum();
    let cpu: f64 = rows
        .iter()
        .map(|row| row["cpu_percent"].as_f64().unwrap_or(0.0))
        .sum();
    json!({
        "schema": SCHEMA,
        "service": service_filter,
        "grace": grace,
        "applied": applied,
        "count": rows.len(),
        "counts": {
            "active": filter_instances(rows, "state", "active"),
            "idle": filter_instances(rows, "state", "idle"),
            "shared": filter_instances(rows, "state", "shared"),
            "orphan": filter_instances(rows, "state", "orphan"),
            "unknown": filter_instances(rows, "state", "unknown"),
            "managed": filter_instances(rows, "ownership", "harness"),
            "external": filter_instances(rows, "ownership", "external"),
            "reclaimable": rows.iter().filter(|row| row["reclaimable"] == json!(true)).count(),
        },
        "rss_kib": rss,
        "cpu_percent": (cpu * 10.0).round() / 10.0,
        "instances": rows,
        "groups": groups,
        "receipts": {
            "total": receipts_total,
            "matched": rows.iter().filter(|row| row["receipt"].is_object()).count(),
            "stale": stale,
        },
        "reclaimed": applied_out.reclaimed,
        "pending": applied_out.pending,
        "kept": applied_out.kept,
        "recorded": applied_out.recorded,
        "pruned_receipts": applied_out.pruned_receipts,
        "notes": notes,
    })
}

fn filter_instances(rows: &[Value], field: &str, state: &str) -> usize {
    rows.iter().filter(|row| row[field] == json!(state)).count()
}

/// What `--apply` did, in the document's own shape.
#[derive(Debug, Default, Clone)]
pub struct Applied {
    pub reclaimed: Vec<Value>,
    pub kept: Vec<Value>,
    pub pending: Vec<Value>,
    pub pruned_receipts: Vec<String>,
    pub recorded: Vec<String>,
}
