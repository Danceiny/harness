//! MCP stdio instances across processes: who owns them, what they cost, and which orphaned ones
//! harness may safely reclaim (#637).
//!
//! An stdio MCP server is a child of the client that launched it: its stdin and stdout pipe or
//! socket pair is the session. A client that crashes, or reconnects without stopping its old
//! server, leaves a server behind; under one Codex parent, twenty-one `kimi-cu` instances were
//! once found. A process's name alone never proves it leaked, so every judgement here rests on
//! evidence read from the process table, and harness never stops anything it did not launch or
//! register:
//!
//! - **ownership**: a *receipt* written by `harness mcp relay -- <server>` (a transparent `exec`
//!   that replaces itself with the server, so clients keep direct stdio), or a matching process
//!   *lease* (`harness lease add process <pid>`, including the ones hooks register). Anything else
//!   is external and diagnose-only.
//! - **identity**: the pid is always paired with the process start token the leases use (`tick N`
//!   from `/proc` on Linux, `ps`'s `lstart` on macOS). A receipt or lease whose start token
//!   differs from the live process is a record of a process that is gone and a number that was
//!   reused; it is never matched, and that process is never signalled.
//! - **judgement**: a live parent (not a reaper, and for a receipt the recorded parent's start
//!   too), stdio peers still held by a live process, a process that leads its own process group
//!   after its parent is gone (a daemon, possibly shared), or an active lease all mean *do not
//!   kill*. Stdio that cannot be checked (`lsof` missing, or no answer) is unknown, not idle. Only
//!   a harness-managed process whose parent is gone, whose stdio is proven to have no live holder,
//!   and that has been observed orphaned for the whole grace period is reclaimed (`--apply`),
//!   through the same guarded stop `leases::stop_family` / `leases::release` the reclaim work uses.
//!   Reclaiming twice is a no-op the second time.
//!
//! Command arguments are shown with the existing redaction rules (mirror credential/contact shapes,
//! inherited `harness secret run` values, sensitive-content spans, URL userinfo) plus option values
//! whose name marks them as secrets. Raw argv never leaves this module into output or receipts.
//!
//! The scan is explicit (`harness resource mcp`, or `--apply`) and is never run from a hook: a hook
//! has no time for `ps` and `lsof`. `harness mcp relay` writes one receipt and execs; it does not
//! scan.

pub mod analysis;
pub mod procs;
pub mod state;
pub mod types;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use serde_json::{json, Value};

use analysis::{
    assess, command_target, excluded_harness_invocation, is_mcp_invocation, service_name,
    Assessment, Facts, DEFAULT_GRACE,
};
use procs::{exact_argv, join_pids, redact_argv, run_lsof, scan_table, stdio_for, LsofSnapshot};
use state::{
    load_orphans, load_receipts, orphan_key, receipt_path, save_orphans, write_receipt, OrphanEntry,
};
use types::{LeaseView, ParentView, ProcRow, Receipt, StdioInfo, Via};

use crate::cli::Args;
use crate::commands::{say, EXIT_OK};
use crate::lineage;
use crate::util::{self, HarnessError, Moment, Result};

fn is_reaper(name: &str) -> bool {
    let base = name.rsplit('/').next().unwrap_or(name).to_ascii_lowercase();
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

// --- parents and leases -------------------------------------------------------------------------

/// Live processes below `pid` in one process table look: a server's own children that inherited
/// its stdio descriptors are its family, not independent consumers.
fn descendants_in(pid: u32, by_pid: &HashMap<u32, ProcRow>) -> HashSet<u32> {
    let mut out = HashSet::new();
    let mut frontier = vec![pid];
    while let Some(at) = frontier.pop() {
        for row in by_pid.values() {
            if row.ppid == at && row.pid != pid && out.insert(row.pid) {
                frontier.push(row.pid);
            }
        }
    }
    out
}

fn parent_view(
    proc: &ProcRow,
    receipt: Option<&Receipt>,
    by_pid: &HashMap<u32, ProcRow>,
) -> ParentView {
    let current = by_pid.get(&proc.ppid);
    let current_name = current.map(|row| row.name.clone()).unwrap_or_else(|| {
        if proc.ppid <= 1 {
            "init".to_string()
        } else {
            "gone".to_string()
        }
    });
    if let Some(receipt) = receipt.filter(|receipt| receipt.parent_pid > 0) {
        let parent = by_pid.get(&receipt.parent_pid);
        let start_ok = receipt.parent_started.is_empty()
            || parent.is_some_and(|row| row.started == receipt.parent_started);
        let alive =
            parent.is_some_and(|row| start_ok && !is_reaper(&row.name) && row.pid != proc.pid);
        let name = if !receipt.parent_name.is_empty() {
            receipt.parent_name.clone()
        } else {
            parent.map(|row| row.name.clone()).unwrap_or_default()
        };
        return ParentView {
            pid: receipt.parent_pid,
            name,
            started: receipt.parent_started.clone(),
            alive,
            recorded: true,
            current_pid: proc.ppid,
            current_name,
        };
    }
    let parent = by_pid.get(&proc.ppid);
    let alive =
        proc.ppid > 1 && parent.is_some_and(|row| !is_reaper(&row.name) && row.pid != proc.pid);
    ParentView {
        pid: proc.ppid,
        name: if alive {
            parent.map(|row| row.name.clone()).unwrap_or_default()
        } else {
            current_name.clone()
        },
        started: parent.map(|row| row.started.clone()).unwrap_or_default(),
        alive,
        recorded: false,
        current_pid: proc.ppid,
        current_name,
    }
}

fn lease_views_for(
    pid: u32,
    leases: &[crate::leases::Lease],
    seen: &crate::leases::Processes,
) -> (Vec<LeaseView>, bool) {
    let mut views = Vec::new();
    let mut unknown = false;
    for lease in leases {
        if lease.kind != "process" || lease.reference.parse::<u32>().ok() != Some(pid) {
            continue;
        }
        match seen.runs(lease) {
            Ok(true) => {
                let over = crate::reclaim::over(lease, seen);
                views.push(LeaseView {
                    id: lease.id.clone(),
                    held: over.is_none(),
                    over,
                    expires: lease.expires.clone(),
                    task: lease.task.clone(),
                    auto: lease.auto,
                    session: lease.session.clone(),
                });
            }
            Ok(false) => {} // a record of another process that once had this pid
            Err(_) => unknown = true,
        }
    }
    (views, unknown)
}

fn self_and_ancestors(by_pid: &HashMap<u32, ProcRow>) -> HashSet<u32> {
    let mut out = HashSet::new();
    let mut at = std::process::id();
    for _ in 0..lineage::MAX_DEPTH {
        if !out.insert(at) {
            break;
        }
        match by_pid.get(&at) {
            Some(row) if row.ppid != 0 && row.ppid != at => at = row.ppid,
            _ => break,
        }
    }
    out
}

fn receipt_identity(receipt: &Receipt, proc: &ProcRow) -> bool {
    !receipt.started.is_empty() && receipt.started == proc.started
}

/// Why a receipt no longer matches a live process, or `None` when it does.
fn stale_reason(receipt: &Receipt, by_pid: &HashMap<u32, ProcRow>) -> Option<String> {
    match by_pid.get(&receipt.pid) {
        None => Some("the process is gone".to_string()),
        Some(_) if receipt.started.is_empty() => {
            Some("the receipt recorded no start token".to_string())
        }
        Some(row) if receipt.started != row.started => Some(format!(
            "pid {} was reused: receipt recorded start {}, the live process started {}",
            receipt.pid, receipt.started, row.started
        )),
        Some(_) => None,
    }
}

// --- gathering -----------------------------------------------------------------------------------

struct Instance {
    proc: ProcRow,
    service: String,
    argv_redacted: Vec<String>,
    receipt: Option<Receipt>,
    parent: ParentView,
    leases: Vec<LeaseView>,
    stdio: Option<StdioInfo>,
    assessment: Assessment,
}

/// The reachable observations of one scan, for tests and for `collect`.
struct World {
    table: Vec<ProcRow>,
    by_pid: HashMap<u32, ProcRow>,
    receipts: Vec<(PathBuf, Receipt)>,
    leases_views: Vec<(u32, LeaseView, bool)>,
    stdio: Option<LsofSnapshot>,
    other_pids: HashSet<u32>,
}

fn group_candidates(
    table: &[ProcRow],
    receipts: &[(PathBuf, Receipt)],
    service_filter: &str,
    other_pids: &HashSet<u32>,
) -> Vec<(ProcRow, Option<Receipt>)> {
    let receipt_of = |row: &ProcRow| -> Option<Receipt> {
        receipts
            .iter()
            .find(|(_, receipt)| receipt.pid == row.pid && receipt_identity(receipt, row))
            .map(|(_, receipt)| receipt.clone())
    };
    let mut out = Vec::new();
    for row in table {
        if other_pids.contains(&row.pid) {
            continue;
        }
        let receipt = receipt_of(row);
        if receipt.is_some() && excluded_harness_invocation(&row.words) {
            continue; // receipt written, process still harness: not a server yet
        }
        // A cheap look at the `ps` words first: `KERN_PROCARGS2` (or /proc/<pid>/cmdline) is only
        // read for the rows that could be an MCP server or carry a receipt.
        if receipt.is_none() {
            let Some(quick_service) = command_target(&row.words) else {
                continue;
            };
            if !service_filter.is_empty() && !quick_service.eq_ignore_ascii_case(service_filter) {
                continue;
            }
            if !is_mcp_invocation(&row.words, &quick_service) {
                continue;
            }
        }
        let argv = exact_argv(row.pid, &row.words);
        if argv.is_empty() || excluded_harness_invocation(&argv) {
            continue;
        }
        let Some(derived) = command_target(&argv) else {
            continue; // shell -c wrapper; its child is the server if there is one
        };
        let mut proc = row.clone();
        proc.words = argv.clone();
        proc.command = argv.join(" ");
        proc.name = argv
            .first()
            .map(|word| word.rsplit('/').next().unwrap_or(word).to_string())
            .unwrap_or_default();
        let service = receipt
            .as_ref()
            .filter(|one| !one.service.is_empty())
            .map(|one| one.service.clone())
            .unwrap_or(derived);
        if !service_filter.is_empty() && !service.eq_ignore_ascii_case(service_filter) {
            continue;
        }
        let indicator = is_mcp_invocation(&argv, &service);
        if receipt.is_none() && !indicator {
            continue;
        }
        out.push((proc, receipt));
    }
    out.sort_by(|a, b| (a.0.pid, a.0.started.as_str()).cmp(&(b.0.pid, b.0.started.as_str())));
    out
}

impl Instance {
    fn to_row(&self) -> Value {
        let parent = &self.parent;
        let mut parent_json = json!({
            "pid": parent.pid,
            "name": parent.name,
            "alive": parent.alive,
            "recorded_from_launch": parent.recorded,
        });
        if !parent.started.is_empty() {
            parent_json["started"] = json!(parent.started);
        }
        parent_json["current_pid"] = json!(parent.current_pid);
        parent_json["current_name"] = json!(parent.current_name);
        let mut row = json!({
            "pid": self.proc.pid,
            "service": self.service,
            "name": self.proc.name,
            "started": self.proc.started,
            "pgid": self.proc.pgid,
            "rss_kib": self.proc.rss_kib,
            "cpu_percent": self.proc.cpu_percent,
            "command": self.argv_redacted.join(" "),
            "argv": self.argv_redacted,
            "parent": parent_json,
            "ownership": self.assessment.ownership,
            "state": self.assessment.state,
            "eligible_for_reclaim": self.assessment.eligible,
            "reclaimable": self.assessment.reclaimable,
            "reason": self.assessment.reason,
            "evidence": self.assessment.evidence,
            "reclaim_after": self.assessment.reclaim_after.map(util::iso),
            "stdio": self.stdio.as_ref().map(|stdio| json!({
                "connected": stdio.connected,
                "shared": stdio.shared,
                "held_by": stdio.holders,
            })),
            "receipt": self.receipt.as_ref().map(|receipt| json!({
                "id": receipt.id,
                "session": receipt.session,
                "created": receipt.created,
            })),
            "leases": self.leases.iter().map(|lease| json!({
                "id": lease.id,
                "held": lease.held,
                "due": lease.over,
                "expires": lease.expires,
                "task": lease.task,
                "auto": lease.auto,
                "session": lease.session,
            })).collect::<Vec<_>>(),
        });
        if let Some(via) = &self.assessment.via {
            row["reclaim_via"] = json!({"kind": via.kind(), "id": via.id()});
        }
        row
    }
}

/// Assess every candidate against a `World`. Pure apart from `exact_argv` already being resolved.
fn assess_world(
    world: &World,
    service_filter: &str,
    orphans: &BTreeMap<String, OrphanEntry>,
    now: Moment,
    grace: chrono::TimeDelta,
) -> Vec<Instance> {
    let candidates = group_candidates(
        &world.table,
        &world.receipts,
        service_filter,
        &world.other_pids,
    );
    let mut out = Vec::new();
    for (proc, receipt) in candidates {
        let parent = parent_view(&proc, receipt.as_ref(), &world.by_pid);
        let views: Vec<LeaseView> = world
            .leases_views
            .iter()
            .filter(|(pid, _, _)| *pid == proc.pid)
            .map(|(_, view, _)| view.clone())
            .collect();
        let lease_unknown = world
            .leases_views
            .iter()
            .any(|(pid, _, unknown)| *pid == proc.pid && *unknown);
        let stdio = world.stdio.as_ref().and_then(|snap| {
            stdio_for(
                snap,
                proc.pid,
                &world.by_pid,
                &descendants_in(proc.pid, &world.by_pid),
            )
        });
        let since = orphans
            .get(&orphan_key(proc.pid, &proc.started))
            .and_then(|entry| util::parse_iso(&entry.since).ok());
        let group_mates: Vec<u32> = world
            .by_pid
            .values()
            .filter(|row| row.pid != proc.pid && row.pgid == proc.pgid && proc.pgid != 0)
            .map(|row| row.pid)
            .collect();
        let facts = Facts {
            proc: proc.clone(),
            parent: parent.clone(),
            stdio: stdio.clone(),
            lease_unknown,
            group_mates,
        };
        let service = receipt
            .as_ref()
            .filter(|one| !one.service.is_empty())
            .map(|one| one.service.clone())
            .unwrap_or_else(|| service_name(&proc.words));
        let assessment = assess(&facts, receipt.as_ref(), &views, since, now, grace);
        out.push(Instance {
            argv_redacted: redact_argv(&proc.words),
            service,
            receipt,
            proc,
            parent,
            leases: views,
            stdio,
            assessment,
        });
    }
    out
}

// --- collection with real processes --------------------------------------------------------------

struct Collected {
    instances: Vec<Instance>,
    receipts_total: usize,
    stale: Vec<Value>,
    stale_paths: Vec<(PathBuf, Value)>,
    notes: Vec<String>,
    orphans: BTreeMap<String, OrphanEntry>,
}

fn collect(service_filter: &str, now: Moment, grace: chrono::TimeDelta) -> Result<Collected> {
    let table = scan_table()?;
    let by_pid: HashMap<u32, ProcRow> = table.iter().map(|row| (row.pid, row.clone())).collect();
    let (receipts, mut notes) = load_receipts();
    let leases = crate::leases::all_leases(None, "")?;
    let seen = crate::leases::Processes::default();
    let mut leases_views = Vec::new();
    let mut lease_pids: HashSet<u32> = HashSet::new();
    for lease in &leases {
        if lease.kind == "process" {
            if let Ok(pid) = lease.reference.parse::<u32>() {
                lease_pids.insert(pid);
            }
        }
    }
    for pid in &lease_pids {
        let (views, unknown) = lease_views_for(*pid, &leases, &seen);
        for view in views {
            leases_views.push((*pid, view, unknown));
        }
        if unknown {
            leases_views.push((*pid, LeaseView::default(), true));
        }
    }
    let other_pids = self_and_ancestors(&by_pid);
    let candidates = group_candidates(&table, &receipts, service_filter, &other_pids);
    let stdio = if candidates.is_empty() {
        None
    } else {
        let got = run_lsof(&table);
        if got.is_none() {
            notes.push(
                "stdio connections were not checked: lsof is unavailable or did not answer"
                    .to_string(),
            );
        }
        got
    };
    let orphans = load_orphans();
    let world = World {
        table,
        by_pid: by_pid.clone(),
        receipts: receipts.clone(),
        leases_views,
        stdio,
        other_pids,
    };
    let instances = assess_world(&world, service_filter, &orphans, now, grace);

    // Stale receipts: records whose pid is gone or now belongs to another process (PID reuse).
    let mut stale = Vec::new();
    let mut stale_paths = Vec::new();
    for (path, receipt) in &receipts {
        let Some(why) = stale_reason(receipt, &by_pid) else {
            continue;
        };
        stale_paths.push((
            path.clone(),
            json!({"id": receipt.id, "pid": receipt.pid, "service": receipt.service}),
        ));
        if service_filter.is_empty() || receipt.service.eq_ignore_ascii_case(service_filter) {
            stale.push(json!({
                "id": receipt.id,
                "pid": receipt.pid,
                "service": receipt.service,
                "recorded_started": receipt.started,
                "reason": why,
            }));
        }
    }
    Ok(Collected {
        instances,
        receipts_total: receipts.len(),
        stale,
        stale_paths,
        notes,
        orphans,
    })
}

// --- --apply: grace bookkeeping and safe reclamation ------------------------------------------------

fn apply(
    instances: &[Instance],
    stale_paths: &[(PathBuf, Value)],
    mut orphans: BTreeMap<String, OrphanEntry>,
    service_filter: &str,
    now: Moment,
    grace: chrono::TimeDelta,
) -> Result<(analysis::Applied, BTreeMap<String, OrphanEntry>)> {
    let mut out = analysis::Applied::default();
    let mut newly_observed: HashSet<String> = HashSet::new();
    for instance in instances.iter().filter(|one| one.assessment.eligible) {
        let key = orphan_key(instance.proc.pid, &instance.proc.started);
        if !orphans.contains_key(&key) {
            orphans.insert(
                key.clone(),
                OrphanEntry {
                    since: util::iso(now),
                    service: instance.service.clone(),
                },
            );
            newly_observed.insert(key.clone());
            out.recorded.push(key);
        }
    }
    let mut remaining: HashSet<String> = HashSet::new();
    for instance in instances.iter().filter(|one| one.assessment.eligible) {
        let key = orphan_key(instance.proc.pid, &instance.proc.started);
        let Some(since) = orphans
            .get(&key)
            .and_then(|entry| util::parse_iso(&entry.since).ok())
        else {
            remaining.insert(key);
            continue;
        };
        let after = since + grace;
        let ready = !newly_observed.contains(&key) && now - since >= grace;
        if !ready {
            out.pending.push(json!({
                "pid": instance.proc.pid,
                "service": instance.service,
                "since": util::iso(since),
                "reclaim_after": util::iso(after),
                "reason": instance.assessment.reason,
            }));
            remaining.insert(key);
            continue;
        }
        let via = instance.assessment.via.clone().unwrap_or_else(|| {
            Via::Receipt(
                instance
                    .receipt
                    .as_ref()
                    .map(|r| r.id.clone())
                    .unwrap_or_default(),
            )
        });
        let (ok, outcome) = match &via {
            Via::Lease(_) => {
                let mut ok = true;
                let mut messages = Vec::new();
                for lease in instance.leases.iter().filter(|lease| !lease.held) {
                    match crate::leases::release(&lease.id, None) {
                        Ok((released, message, _)) => {
                            messages.push(format!("lease {}: {}", lease.id, message));
                            if !released {
                                ok = false;
                                break;
                            }
                        }
                        Err(error) => {
                            messages.push(format!("lease {}: {}", lease.id, error.message));
                            ok = false;
                            break;
                        }
                    }
                }
                (ok, messages.join("; "))
            }
            Via::Receipt(_) => {
                // stop_family reads the raw `ps`/`/proc` token itself and compares it with what it
                // is given: confirm the raw token still matches the normalized one observed here,
                // then pass the raw token so the comparison is exact.
                let raw = crate::leases::process_start(instance.proc.pid);
                if raw.is_empty() || analysis::norm_start(&raw) != instance.proc.started {
                    (
                        true,
                        "pid now belongs to another process; left alone".to_string(),
                    )
                } else {
                    crate::leases::stop_family(instance.proc.pid, &raw)
                }
            }
        };
        if ok {
            if let Some(receipt) = &instance.receipt {
                let _ = std::fs::remove_file(receipt_path(&receipt.id));
            }
            crate::journal::log(
                "mcp.reclaim",
                None,
                vec![
                    ("pid", json!(instance.proc.pid)),
                    ("service", json!(instance.service)),
                    ("via", json!(via.kind())),
                    ("via_id", json!(via.id())),
                    ("ok", json!(true)),
                    ("outcome", json!(outcome)),
                ],
            );
            out.reclaimed.push(json!({
                "pid": instance.proc.pid,
                "service": instance.service,
                "via": via.kind(),
                "via_id": via.id(),
                "ok": true,
                "outcome": outcome,
            }));
        } else {
            crate::journal::log(
                "mcp.reclaim",
                None,
                vec![
                    ("pid", json!(instance.proc.pid)),
                    ("service", json!(instance.service)),
                    ("via", json!(via.kind())),
                    ("via_id", json!(via.id())),
                    ("ok", json!(false)),
                    ("outcome", json!(outcome)),
                ],
            );
            out.kept.push(json!({
                "pid": instance.proc.pid,
                "service": instance.service,
                "via": via.kind(),
                "via_id": via.id(),
                "ok": false,
                "outcome": outcome,
            }));
            remaining.insert(key);
        }
    }
    // Forget observations of processes that are gone or were reclaimed. With a service filter,
    // another service's observations are left untouched; a full scan prunes only what it looked at.
    let unrelated = |entry: &OrphanEntry| {
        !service_filter.is_empty() && !entry.service.eq_ignore_ascii_case(service_filter)
    };
    orphans.retain(|key, entry| remaining.contains(key) || unrelated(entry));
    for (path, info) in stale_paths {
        if std::fs::remove_file(path).is_ok() {
            if let Some(id) = info["id"].as_str() {
                out.pruned_receipts.push(id.to_string());
            }
        }
    }
    save_orphans(&orphans)?;
    Ok((out, orphans))
}

// --- groups and advice ----------------------------------------------------------------------------

fn build_groups(instances: &[Instance], grace: &str) -> Vec<Value> {
    let mut grouped: BTreeMap<(String, String), Vec<&Instance>> = BTreeMap::new();
    for instance in instances {
        let parent = &instance.parent;
        let pk = if parent.recorded || parent.alive {
            format!("{}:{}", parent.pid, parent.started)
        } else {
            "orphan".to_string()
        };
        grouped
            .entry((instance.service.to_ascii_lowercase(), pk))
            .or_default()
            .push(instance);
    }
    let mut out = Vec::new();
    for (_, members) in grouped {
        let first = members[0];
        let count = members.len();
        let redundant = count > 1;
        let parent = &first.parent;
        let pids: Vec<u32> = members.iter().map(|one| one.proc.pid).collect();
        let origin = if parent.alive {
            format!(
                "launched by live parent {} pid {}{}",
                parent.name,
                parent.pid,
                if parent.started.is_empty() {
                    String::new()
                } else {
                    format!(" (start {})", parent.started)
                }
            )
        } else if parent.recorded {
            format!(
                "left behind by parent {} pid {} (start {}), which is gone; now parented by {} pid {}",
                parent.name, parent.pid, parent.started, parent.current_name, parent.current_pid
            )
        } else {
            format!(
                "parent is gone; reparented to {} pid {}",
                parent.current_name, parent.current_pid
            )
        };
        let service = &first.service;
        let managed_orphans = members.iter().filter(|one| one.assessment.eligible).count();
        let states: BTreeSet<&str> = members.iter().map(|one| one.assessment.state).collect();
        let state = if states.len() == 1 {
            states.iter().next().copied().unwrap_or("").to_string()
        } else {
            "mixed".to_string()
        };
        let advice = if redundant {
            let mut text = format!(
                "{} instances of `{service}` share one parent. One stdio server per client session is normally enough: close the extra sessions or restart the client (it stops its children), or stop the extra pids yourself ({}). Harness never stops active or external instances. Launch future servers through `harness mcp relay -- <server>` so harness records ownership and can reclaim orphans after the grace period",
                count,
                join_pids(&pids),
            );
            if managed_orphans > 0 {
                text.push_str(&format!(
                    "; `harness resource mcp --service {service} --apply` reclaims the {} managed orphan(s) once their grace period ({grace}) has passed",
                    managed_orphans
                ));
            }
            text.push('.');
            text
        } else {
            let only = first;
            match only.assessment.state {
                "active" => "A live client parent owns this instance; nobody else should stop it.".to_string(),
                "idle" => "The parent is alive but the stdio peers are closed; the client may have dropped the connection. Harness leaves it alone while the parent lives.".to_string(),
                "shared" => "Shared or detached ownership; harness leaves it alone.".to_string(),
                "unknown" => "Ownership could not be established; harness leaves it alone.".to_string(),
                "orphan" if only.assessment.eligible => format!(
                    "Managed orphan: `harness resource mcp --service {service} --apply` starts or advances the grace period and reclaims it after {grace}."
                ),
                "orphan" if only.assessment.ownership == "harness" => {
                    "Managed orphan held by a lease or otherwise not due; `harness lease list` shows what holds it.".to_string()
                }
                "orphan" => format!(
                    "External orphan: diagnose only. Stop it yourself with `kill {}` or restart its client; launch through `harness mcp relay -- <server>` so harness can reclaim future orphans.",
                    only.proc.pid
                ),
                _ => String::new(),
            }
        };
        let mut parent_json = json!({
            "pid": parent.pid,
            "name": parent.name,
            "alive": parent.alive,
        });
        if !parent.started.is_empty() {
            parent_json["started"] = json!(parent.started);
        }
        out.push(json!({
            "service": service,
            "parent": parent_json,
            "count": count,
            "pids": pids,
            "state": state,
            "redundant": redundant,
            "origin": origin,
            "advice": advice,
        }));
    }
    out
}

// --- printing ------------------------------------------------------------------------------------

fn print_human(service_filter: &str, doc: &Value, applied: bool) {
    let instances = doc["instances"].as_array().cloned().unwrap_or_default();
    let heading = if service_filter.is_empty() {
        "MCP stdio instances".to_string()
    } else {
        format!("MCP service {service_filter}")
    };
    if instances.is_empty() {
        say(&format!("{heading}: no live instances detected."));
    } else {
        let counts = &doc["counts"];
        let rss = doc["rss_kib"].as_u64().unwrap_or(0);
        let cpu = doc["cpu_percent"].as_f64().unwrap_or(0.0);
        say(&format!(
            "{heading}: {} instance(s), {} RSS, {:.1}% CPU — managed {}, external {}; active {}, idle {}, shared {}, orphan {}, unknown {}",
            instances.len(),
            util::human_size(rss.saturating_mul(1024)),
            cpu,
            counts["managed"],
            counts["external"],
            counts["active"],
            counts["idle"],
            counts["shared"],
            counts["orphan"],
            counts["unknown"],
        ));
        for group in doc["groups"].as_array().into_iter().flatten() {
            if group["redundant"] != Value::Bool(true) {
                continue;
            }
            say(&format!(
                "  REDUNDANT: {} instances of {} — {}",
                group["count"], group["service"], group["origin"]
            ));
            say(&format!(
                "    advice: {}",
                group["advice"].as_str().unwrap_or("")
            ));
        }
        for row in &instances {
            say(&format!(
                "  pid {} {} [{}] {} — {}",
                row["pid"], row["service"], row["ownership"], row["state"], row["reason"]
            ));
            say(&format!(
                "    rss {} KiB, cpu {:.1}%; command: {}",
                row["rss_kib"],
                row["cpu_percent"].as_f64().unwrap_or(0.0),
                row["command"].as_str().unwrap_or("")
            ));
            for line in row["evidence"].as_array().into_iter().flatten() {
                say(&format!("    evidence: {}", line.as_str().unwrap_or("")));
            }
        }
    }
    for note in doc["notes"].as_array().into_iter().flatten() {
        say(&format!("note: {}", note.as_str().unwrap_or("")));
    }
    if applied {
        for row in doc["reclaimed"].as_array().into_iter().flatten() {
            say(&format!(
                "reclaimed {} pid {} via {} {}: {}",
                row["service"], row["pid"], row["via"], row["via_id"], row["outcome"]
            ));
        }
        for row in doc["kept"].as_array().into_iter().flatten() {
            say(&format!(
                "KEPT {} pid {} via {} {}: {}",
                row["service"], row["pid"], row["via"], row["via_id"], row["outcome"]
            ));
        }
        for row in doc["pending"].as_array().into_iter().flatten() {
            say(&format!(
                "pending {} pid {}: grace started {}, reclaimable after {}",
                row["service"], row["pid"], row["since"], row["reclaim_after"]
            ));
        }
        for id in doc["pruned_receipts"].as_array().into_iter().flatten() {
            say(&format!(
                "pruned stale receipt {}",
                id.as_str().unwrap_or("")
            ));
        }
    }
}

// --- commands -------------------------------------------------------------------------------------

/// `harness resource mcp [--service NAME] [--json] [--apply] [--grace DURATION]`.
pub fn cmd_resource(args: &Args) -> Result<i32> {
    let service_filter = args.opt("service").trim().to_string();
    let apply_asked = args.flag("apply");
    let given_grace = args.opt("grace").trim();
    let grace_text = if given_grace.is_empty() {
        DEFAULT_GRACE.to_string()
    } else {
        given_grace.to_string()
    };
    let grace = util::parse_duration(&grace_text)?;
    if grace < chrono::TimeDelta::zero() {
        return Err(HarnessError::new("--grace must not be negative"));
    }
    let now = util::now();
    let _guard = if apply_asked {
        Some(util::locked(
            &crate::paths::home().join("mcp-reclaim"),
            util::LOCK_TIMEOUT,
        )?)
    } else {
        None
    };
    let collected = collect(&service_filter, now, grace)?;
    let mut instances = collected.instances;
    let mut stale = collected.stale;
    let mut notes = collected.notes;
    let mut receipts_total = collected.receipts_total;
    let mut applied_out = analysis::Applied::default();
    if apply_asked {
        let (out, _) = apply(
            &instances,
            &collected.stale_paths,
            collected.orphans,
            &service_filter,
            now,
            grace,
        )?;
        applied_out = out;
        if !applied_out.reclaimed.is_empty() || !applied_out.pruned_receipts.is_empty() {
            // The report describes the state after the action: a reclaimed process and a pruned
            // receipt are both gone now.
            let observed = collect(&service_filter, now, grace)?;
            instances = observed.instances;
            stale = observed.stale;
            notes = observed.notes;
            receipts_total = observed.receipts_total;
        }
    }
    let rows: Vec<Value> = instances.iter().map(Instance::to_row).collect();
    let groups = build_groups(&instances, &grace_text);
    let doc = analysis::json_document(
        &service_filter,
        &grace_text,
        apply_asked,
        &rows,
        &groups,
        &stale,
        &notes,
        &applied_out,
        receipts_total,
    );
    if args.flag("json") {
        say(&crate::auth::python_json(&doc, false, false, Some(2)));
    } else {
        print_human(&service_filter, &doc, apply_asked);
    }
    Ok(EXIT_OK)
}

fn resolve_program(program: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    if program.contains('/') {
        let path = PathBuf::from(program);
        return path.is_file().then_some(path);
    }
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(program);
        let executable = std::fs::metadata(&candidate)
            .ok()
            .is_some_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0);
        if executable {
            return Some(candidate);
        }
    }
    None
}

/// `harness mcp relay [--service NAME] -- <command> [args]`: record a receipt and `exec` the
/// server. Stdio is inherited untouched, so an MCP client calls its server exactly as before.
pub fn cmd_relay(args: &Args) -> Result<i32> {
    let mut words = args.list("command");
    if words.first().map(String::as_str) == Some("--") {
        words.remove(0);
    }
    if words.is_empty() {
        return Err(HarnessError::new(
            "give the MCP server command after `--`: harness mcp relay -- <command> [args]",
        ));
    }
    let given = words[0].clone();
    let Some(program) = resolve_program(&given) else {
        return Err(HarnessError::new(format!(
            "mcp relay: command not found: {given}"
        )));
    };
    let mut exec_words = vec![program.to_string_lossy().into_owned()];
    exec_words.extend(words[1..].iter().cloned());
    let asked = args.opt("service").trim();
    let service = if !asked.is_empty() {
        asked.to_string()
    } else {
        command_target(&exec_words)
            .or_else(|| Some(service_name(&exec_words)))
            .unwrap_or_default()
    };
    if service.is_empty() {
        return Err(HarnessError::new(
            "mcp relay: cannot tell the service name; pass --service <name>",
        ));
    }
    let redacted = redact_argv(&exec_words);
    let id = util::new_id("MC")?;
    let pid = std::process::id();
    let parent_pid = std::os::unix::process::parent_id();
    let receipt = Receipt {
        schema: analysis::RECEIPT_SCHEMA.to_string(),
        id: id.clone(),
        service: service.clone(),
        pid,
        started: analysis::norm_start(&crate::leases::process_start(pid)),
        parent_pid,
        parent_started: analysis::norm_start(&crate::leases::process_start(parent_pid)),
        parent_name: lineage::describe(parent_pid)
            .map(|(_, _, name)| name)
            .unwrap_or_default(),
        session: crate::tasks::current_session(),
        command: redacted.join(" "),
        argv: redacted,
        cwd: std::env::current_dir()
            .map(|dir| dir.to_string_lossy().into_owned())
            .unwrap_or_default(),
        created: util::iso(util::now()),
    };
    let path = receipt_path(&id);
    match write_receipt(&receipt) {
        Ok(()) => {
            crate::journal::log(
                "mcp.launch",
                None,
                vec![
                    ("pid", json!(pid)),
                    ("service", json!(service)),
                    ("receipt", json!(id)),
                ],
            );
        }
        Err(error) => {
            // A receipt is bookkeeping: it must not stop the client's server from running.
            eprintln!(
                "harness mcp relay: could not record receipt {}: {}; starting the server unrecorded",
                id, error.message
            );
        }
    }
    use std::os::unix::process::CommandExt;
    let error = std::process::Command::new(&program)
        .args(&exec_words[1..])
        .exec();
    let _ = std::fs::remove_file(&path);
    Err(HarnessError::new(format!(
        "mcp relay could not start {}: {}",
        given, error
    )))
}
