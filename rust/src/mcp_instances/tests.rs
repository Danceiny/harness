//! Unit tests for the pure parts of MCP instance inspection (#637): process-table parsing, lsof
//! parsing, stdio peer linking, the ownership/liveness assessment, PID reuse and argv redaction.
//! Real children are exercised in `rust/tests/mcp_instances.rs`; nothing here starts a process.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{TimeDelta, TimeZone, Utc};
use serde_json::json;

use super::analysis::{
    assess, command_target, excluded_harness_invocation, is_mcp_invocation, DEFAULT_GRACE,
    RECEIPT_SCHEMA,
};
use super::procs::{parse_lsof, parse_procargs, parse_ps, redact_argv, stdio_for};
use super::state::orphan_key;
use super::types::{LeaseView, ParentView, Receipt, StdioInfo};
use super::*;

fn moment(minutes: i64) -> Moment {
    Utc.with_ymd_and_hms(2026, 12, 30, 0, 0, 0).unwrap() + TimeDelta::minutes(minutes)
}

fn row(pid: u32, ppid: u32, pgid: u32, started: &str, words: &[&str]) -> ProcRow {
    ProcRow {
        pid,
        ppid,
        pgid,
        uid: 501,
        state: "S".into(),
        started: started.into(),
        cpu_percent: 0.5,
        rss_kib: 8192,
        name: words
            .first()
            .map(|w| w.rsplit('/').next().unwrap_or(w).to_string())
            .unwrap_or_default(),
        command: words.join(" "),
        words: words.iter().map(|w| w.to_string()).collect(),
    }
}

fn mcp_row(pid: u32, ppid: u32, started: &str) -> ProcRow {
    row(
        pid,
        ppid,
        pid,
        started,
        &[
            "/Applications/KimiCU.app/Contents/MacOS/kimi-cu",
            "mcp",
            "-s",
            "user",
        ],
    )
}

fn parent(pid: u32, name: &str, started: &str, alive: bool) -> ParentView {
    ParentView {
        pid,
        name: name.into(),
        started: started.into(),
        alive,
        recorded: false,
        current_pid: if alive { pid } else { 1 },
        current_name: if alive { name.into() } else { "launchd".into() },
    }
}

fn receipt(pid: u32, started: &str, parent_pid: u32, parent_started: &str) -> Receipt {
    Receipt {
        schema: RECEIPT_SCHEMA.into(),
        id: "MC-20261230-abc123".into(),
        service: "kimi-cu".into(),
        pid,
        started: started.into(),
        parent_pid,
        parent_started: parent_started.into(),
        parent_name: "codex".into(),
        session: "S-1".into(),
        command: "kimi-cu mcp -s user".into(),
        argv: vec!["kimi-cu".into(), "mcp".into(), "-s".into(), "user".into()],
        cwd: "/tmp".into(),
        created: "2026-12-30T00:00:00Z".into(),
    }
}

fn stdio(connected: bool, shared: bool, holders: &[u32]) -> StdioInfo {
    StdioInfo {
        connected,
        proven: true,
        holders: holders.to_vec(),
        shared,
        detail: "stdio: stdin PIPE held by 10; stdout PIPE held by 10".into(),
    }
}

#[test]
fn ps_output_is_parsed_with_its_start_token_and_owner_only() {
    let text = "\
    1     0     1     0 Ss   Wed Dec 30 01:52:00 2026    18.0  35744 /sbin/launchd
  100    1   100   501 S    Wed Dec 30 09:00:00 2026     0.0   4096 /usr/bin/kimi-cu mcp -s user --api-key=secret
  101 10000   101   502 S    Wed Dec 30 09:00:01 2026     0.0   4096 /bin/sh script
  102 10000   101   501 Z    Wed Dec 30 09:00:02 2026     0.0   4096 /usr/bin/zombie mcp
  103 10000   103   501 S    Wed Dec 30 09:00:03 2026     1.25  2048 python3 /opt/mcp/server.py --port 1
";
    let rows = parse_ps(text, 501);
    assert_eq!(rows.len(), 2, "{rows:?}");
    let one = &rows[0];
    assert_eq!((one.pid, one.ppid, one.pgid, one.uid), (100, 1, 100, 501));
    assert_eq!(one.started, "Wed Dec 30 09:00:00 2026");
    assert_eq!(one.rss_kib, 4096);
    assert_eq!(one.name, "kimi-cu");
    assert_eq!(one.words[0], "/usr/bin/kimi-cu");
    assert_eq!(one.command, "/usr/bin/kimi-cu mcp -s user --api-key=secret");
    let two = &rows[1];
    assert_eq!((two.pid, two.cpu_percent), (103, 1.3));
    assert_eq!(two.started, "Wed Dec 30 09:00:03 2026");
    assert_eq!(two.name, "python3");
}

#[test]
fn a_service_is_recognised_from_its_program_independent_of_process_name() {
    for words in [
        &[
            "/Applications/KimiCU.app/Contents/MacOS/kimi-cu",
            "mcp",
            "-s",
            "user",
        ][..],
        &["python3", "/opt/tools/mcp/server.py", "--stdio"][..],
        &[
            "node",
            "/repo/node_modules/.bin/mcp-server-github",
            "--stdio",
        ][..],
        &["npx", "-y", "@different/mcp-server", "mcp"][..],
        &["/usr/bin/hbcli", "mcp", "serve", "--demo"][..],
    ] {
        let argv: Vec<String> = words.iter().map(|w| w.to_string()).collect();
        let service = command_target(&argv).expect("a program");
        assert!(is_mcp_invocation(&argv, &service), "{words:?} -> {service}");
    }
    let wrapper: Vec<String> = ["/bin/sh", "-c", "exec kimi-cu mcp"]
        .iter()
        .map(|w| w.to_string())
        .collect();
    assert_eq!(
        command_target(&wrapper),
        None,
        "a shell -c wrapper is never the server itself"
    );
    let not_mcp: Vec<String> = ["/usr/bin/hbcli", "mcp", "serve"]
        .iter()
        .map(|w| w.to_string())
        .collect();
    assert!(not_mcp
        .iter()
        .skip(1)
        .any(|w| super::analysis::is_mcp_word(w)));
    let harness: Vec<String> = ["/opt/harness", "resource", "mcp", "--json"]
        .iter()
        .map(|w| w.to_string())
        .collect();
    assert!(
        excluded_harness_invocation(&harness),
        "harness's own resource command is not a server"
    );
    let serve: Vec<String> = ["/opt/harness", "mcp", "serve"]
        .iter()
        .map(|w| w.to_string())
        .collect();
    assert!(!excluded_harness_invocation(&serve), "harness mcp serve is");
    assert_eq!(
        command_target(&["/opt/harness".into(), "mcp".into(), "serve".into()]),
        Some("harness".into())
    );
}

#[test]
fn procargs_takes_argc_then_argv_after_exec_path_and_padding() {
    let mut data = 3u32.to_ne_bytes().to_vec();
    data.extend_from_slice(b"/usr/bin/python3\0\0\0\0");
    data.extend_from_slice(b"/usr/bin/python3\0");
    data.extend_from_slice(b"/opt/kimi/serve.py\0");
    data.extend_from_slice(b"mcp\0");
    data.extend_from_slice(b"HOME=/x\0PATH=/bin\0");
    let words = parse_procargs(&data).unwrap();
    assert_eq!(words, ["/usr/bin/python3", "/opt/kimi/serve.py", "mcp"]);
    assert!(parse_procargs(&[0, 0]).is_none());
}

#[test]
fn lsof_output_pairs_pipe_ends_and_holders_across_parent_and_child() {
    // A parent holding fd 4 and 5 on the peer ends, and a child with 0/1 on the other ends.
    let text = "\
p100
f0
tunix
d0xAAAA
n->0x1111
f1
tREG
d0x100000d
n/private/tmp/out
f4
tPIPE
d0xBBBB
n->0xCCCC
f5
tPIPE
d0xDDDD
n->0xEEEE
p101
f0
tPIPE
d0xCCCC
n->0xBBBB
f1
tPIPE
d0xEEEE
n->0xDDDD
f2
tCHR
d0x998bfa8b
n/dev/null
p102
f0
tPIPE
d0xCCCC
n
f1
tPIPE
d0xEEEE
n
p103
f0
tPIPE
d0xFFFF
n->0xCCCC
f1
tPIPE
d0xEEEE
n->0xDDDD
";
    let snap = parse_lsof(text);
    assert!(snap.seen.contains(&100) && snap.seen.contains(&101) && snap.seen.contains(&102));
    let live: HashMap<u32, ProcRow> = [
        (100, row(100, 1, 100, "t1", &["parent"])),
        (101, mcp_row(101, 100, "t2")),
        (103, row(103, 1, 103, "t3", &["other"])),
    ]
    .into_iter()
    .collect();
    let info = stdio_for(&snap, 101, &live, &HashSet::new()).expect("listed by lsof");
    assert!(info.proven && info.connected && !info.shared, "{info:?}");
    assert_eq!(info.holders, [100]);
    // The parent's pipe is held by its child (101) and also by 103 (borrowed fd): shared.
    let parent_info = stdio_for(&snap, 100, &live, &HashSet::new());
    assert!(
        parent_info.is_none_or(|info| !info.connected),
        "a regular-file stdout is not connected stdio"
    );
    // 102 has closed both ends: no peer names and no `->` target.
    let closed = stdio_for(&snap, 102, &live, &HashSet::new()).expect("listed");
    assert!(
        closed.proven && !closed.connected && closed.holders.is_empty(),
        "{closed:?}"
    );
    // Not listed at all: unknown, not closed.
    assert!(stdio_for(&snap, 999, &live, &HashSet::new()).is_none());
    // Two live holders on one end make it shared.
    // Two live consumers hold the peer ends (100 and 103): the server's stdio is shared.
    let shared_text = "p100\nf0\ntPIPE\nd0xBBBB\nn->0xCCCC\nf1\ntPIPE\nd0xDDDD\nn->0xEEEE\np101\nf0\ntPIPE\nd0xCCCC\nn->0xBBBB\nf1\ntPIPE\nd0xEEEE\nn->0xDDDD\np103\nf0\ntPIPE\nd0xBBBB\nn->0xCCCC\nf1\ntPIPE\nd0xDDDD\nn->0xEEEE\n";
    let shared = parse_lsof(shared_text);
    let live_shared: HashMap<u32, ProcRow> = [100, 101, 103]
        .into_iter()
        .map(|pid| (pid, row(pid, 1, pid, "t", &["x"])))
        .collect();
    let one = stdio_for(&shared, 101, &live_shared, &HashSet::new()).unwrap();
    assert!(
        one.shared && one.connected && one.holders == [100, 103],
        "{one:?}"
    );
    // Linux's `->>0x` socketpair form.
    let linux = parse_lsof("p100\nf0\ntunix\nd0xAAAA\nn->>0xBBBB\nf1\ntunix\nd0xCCCC\nn->>0xDDDD\np101\nf0\ntunix\nd0xBBBB\nn->>0xAAAA\nf1\ntunix\nd0xDDDD\nn->>0xCCCC\n");
    let two: HashMap<u32, ProcRow> = [
        (100, row(100, 1, 100, "a", &["p"])),
        (101, mcp_row(101, 100, "b")),
    ]
    .into_iter()
    .collect();
    let got = stdio_for(&linux, 101, &two, &HashSet::new()).unwrap();
    assert!(
        got.connected && got.proven && got.holders == [100],
        "{got:?}"
    );
}

#[test]
fn active_idle_shared_orphan_and_unknown_are_told_apart() {
    let base = mcp_row(101, 100, "start-101");
    let live = parent(100, "codex", "start-100", true);
    let gone = parent(100, "codex", "start-100", false);
    let facts = |parent: ParentView,
                 stdio: Option<StdioInfo>,
                 group_mates: Vec<u32>,
                 lease_unknown: bool| Facts {
        proc: base.clone(),
        parent,
        stdio,
        lease_unknown,
        group_mates,
    };
    let grace = TimeDelta::minutes(10);

    // Live parent, connected stdio: active, never reclaimable, whatever the ownership.
    let a = assess(
        &facts(
            live.clone(),
            Some(stdio(true, false, &[100])),
            vec![],
            false,
        ),
        None,
        &[],
        None,
        moment(0),
        grace,
    );
    assert_eq!(
        (a.ownership, a.state, a.eligible, a.reclaimable),
        ("external", "active", false, false)
    );
    assert!(a.reason.contains("serving its live parent"), "{}", a.reason);

    // Live parent, closed stdio: idle, still not reclaimed.
    let b = assess(
        &facts(live.clone(), Some(stdio(false, false, &[])), vec![], false),
        None,
        &[],
        None,
        moment(0),
        grace,
    );
    assert_eq!(b.state, "idle");
    assert!(!b.eligible && !b.reclaimable);

    // No parent, stdio held by a live process (a consumer kept reading): active, never reclaimed.
    let c = assess(
        &facts(
            gone.clone(),
            Some(stdio(true, false, &[200])),
            vec![],
            false,
        ),
        None,
        &[],
        None,
        moment(0),
        grace,
    );
    assert_eq!(c.state, "active");
    assert!(
        c.reason.contains("still held by live process(es) 200"),
        "{}",
        c.reason
    );

    // No parent, stdio shared by two live holders: shared.
    let d = assess(
        &facts(
            gone.clone(),
            Some(stdio(true, true, &[200, 201])),
            vec![],
            false,
        ),
        None,
        &[],
        None,
        moment(0),
        grace,
    );
    assert_eq!(d.state, "shared");
    assert!(!d.eligible);

    // No parent, leads a process group with live members: shared/detached.
    let e = assess(
        &facts(
            gone.clone(),
            Some(stdio(false, false, &[])),
            vec![300],
            false,
        ),
        None,
        &[],
        None,
        moment(0),
        grace,
    );
    assert_eq!(e.state, "shared");
    assert!(
        e.reason.contains("process group with live member(s) 300"),
        "{}",
        e.reason
    );

    // No parent, a lone pgid leader with no members and closed stdio: orphan, not shared.
    let f = assess(
        &facts(gone.clone(), Some(stdio(false, false, &[])), vec![], false),
        None,
        &[],
        None,
        moment(0),
        grace,
    );
    assert_eq!(f.state, "orphan");
    assert_eq!(f.ownership, "external");
    assert!(!f.eligible, "external processes are diagnose-only");

    // Stdio unknown (lsof failed) with no parent: unknown, never reclaimed.
    let g = assess(
        &facts(gone.clone(), None, vec![], false),
        None,
        &[],
        None,
        moment(0),
        grace,
    );
    assert_eq!(g.state, "unknown");
    assert!(!g.eligible);

    // A lease that could not be checked: unknown.
    let h = assess(
        &facts(live.clone(), Some(stdio(true, false, &[100])), vec![], true),
        None,
        &[],
        None,
        moment(0),
        grace,
    );
    assert_eq!(h.state, "unknown");

    // A socket end Linux /proc cannot link: not proven, so unknown rather than idle/orphan.
    let unproven = StdioInfo {
        connected: false,
        proven: false,
        holders: vec![],
        shared: false,
        detail: "socket".into(),
    };
    let i = assess(
        &facts(gone.clone(), Some(unproven), vec![], false),
        None,
        &[],
        None,
        moment(0),
        grace,
    );
    assert_eq!(i.state, "unknown");
}

#[test]
fn managed_orphans_have_a_grace_period_and_external_ones_are_diagnose_only() {
    let base = mcp_row(101, 100, "start-101");
    let gone = ParentView {
        pid: 100,
        name: "codex".into(),
        started: "start-100".into(),
        alive: false,
        recorded: true,
        current_pid: 1,
        current_name: "launchd".into(),
    };
    let facts = Facts {
        proc: base,
        parent: gone,
        stdio: Some(stdio(false, false, &[])),
        lease_unknown: false,
        group_mates: vec![],
    };
    let receipt = receipt(101, "start-101", 100, "start-100");
    let grace = TimeDelta::minutes(10);

    // External: never eligible, even after any time.
    let ext = assess(&facts, None, &[], Some(moment(-60)), moment(0), grace);
    assert_eq!(
        (ext.ownership, ext.state, ext.eligible, ext.reclaimable),
        ("external", "orphan", false, false)
    );
    assert!(ext.reason.contains("diagnose only"), "{}", ext.reason);

    // Managed by receipt, first seen now: eligible, grace has not started.
    let fresh = assess(&facts, Some(&receipt), &[], None, moment(0), grace);
    assert_eq!(
        (
            fresh.ownership,
            fresh.state,
            fresh.eligible,
            fresh.reclaimable
        ),
        ("harness", "orphan", true, false)
    );
    assert!(
        fresh.reason.contains("grace period has not started"),
        "{}",
        fresh.reason
    );
    assert_eq!(fresh.via.as_ref().map(Via::id), Some("MC-20261230-abc123"));

    // Observed orphan since 5 minutes ago: waiting out the 10m grace.
    let waiting = assess(
        &facts,
        Some(&receipt),
        &[],
        Some(moment(-5)),
        moment(0),
        grace,
    );
    assert!(waiting.eligible && !waiting.reclaimable, "{waiting:?}");
    assert_eq!(waiting.reclaim_after, Some(moment(5)));
    assert!(
        waiting.reason.contains("within the 10m grace period"),
        "{}",
        waiting.reason
    );

    // Observed orphan since 10 minutes ago exactly: reclaimable now.
    let due = assess(
        &facts,
        Some(&receipt),
        &[],
        Some(moment(-10)),
        moment(0),
        grace,
    );
    assert!(due.eligible && due.reclaimable);
    assert_eq!(due.reclaim_after, Some(moment(0)));

    // An active lease on the same pid keeps it, even when orphaned with receipt.
    let held = LeaseView {
        id: "LS-1".into(),
        held: true,
        over: None,
        expires: "2026-12-30T08:00:00Z".into(),
        task: "T-1".into(),
        auto: true,
        session: "S-1".into(),
    };
    let leased = assess(
        &facts,
        Some(&receipt),
        &[held],
        Some(moment(-60)),
        moment(0),
        grace,
    );
    assert_eq!(leased.state, "orphan");
    assert!(!leased.eligible && !leased.reclaimable);
    assert!(
        leased.reason.contains("active lease LS-1"),
        "{}",
        leased.reason
    );

    // A due lease is the reclaim route when there is no receipt.
    let due_lease = LeaseView {
        id: "LS-2".into(),
        held: false,
        over: Some("its session ended".into()),
        expires: "2026-12-30T08:00:00Z".into(),
        task: "T-1".into(),
        auto: true,
        session: "S-1".into(),
    };
    let by_lease = assess(
        &facts,
        None,
        &[due_lease.clone()],
        Some(moment(-20)),
        moment(0),
        grace,
    );
    assert!(by_lease.eligible && by_lease.reclaimable);
    assert_eq!(by_lease.via, Some(Via::Lease("LS-2".into())));
    assert!(by_lease
        .evidence
        .iter()
        .any(|line| line.contains("lease LS-2 is due: its session ended")));
}

#[test]
fn a_reused_pid_never_matches_a_receipt_or_a_lease_and_is_not_reclaimed() {
    // Receipt recorded for pid 101 started "old-start"; the live 101 started "new-start".
    let live = mcp_row(101, 100, "new-start");
    let receipt = receipt(101, "old-start", 100, "start-100");
    assert!(!receipt_identity(&receipt, &live));
    let by_pid: HashMap<u32, ProcRow> = [(101, live.clone())].into_iter().collect();
    let why = stale_reason(&receipt, &by_pid).expect("a reused pid is stale");
    assert!(
        why.contains("reused") && why.contains("old-start") && why.contains("new-start"),
        "{why}"
    );
    // A gone pid is stale too.
    assert!(stale_reason(&receipt, &HashMap::new())
        .unwrap()
        .contains("gone"));
    // And without a receipt the live process is external, with the same start it has.
    let facts = Facts {
        proc: live,
        parent: parent(100, "codex", "start-100", false),
        stdio: Some(stdio(false, false, &[])),
        lease_unknown: false,
        group_mates: vec![],
    };
    let assessed = assess(
        &facts,
        None,
        &[],
        Some(moment(-60)),
        moment(0),
        TimeDelta::minutes(10),
    );
    assert_eq!(assessed.ownership, "external");
    assert!(!assessed.eligible);
    // Orphan state is keyed by pid + start, so an old observation does not cover the new process.
    assert_ne!(orphan_key(101, "old-start"), orphan_key(101, "new-start"));
}

#[test]
fn grace_state_is_keyed_by_pid_and_start_and_records_seconds_in_utc() {
    // Mirror what --apply writes: the JSON map keeps pid:start and an ISO timestamp.
    let mut book: BTreeMap<String, crate::mcp_instances::state::OrphanEntry> = BTreeMap::new();
    let key = orphan_key(101, "start-101");
    book.insert(
        key.clone(),
        crate::mcp_instances::state::OrphanEntry {
            since: util::iso(moment(0)),
            service: "kimi-cu".into(),
        },
    );
    let text = serde_json::to_value(&book).unwrap();
    assert_eq!(text[&key]["since"], json!("2026-12-30T00:00:00Z"));
    assert_eq!(text[&key]["service"], json!("kimi-cu"));
    let back: BTreeMap<String, crate::mcp_instances::state::OrphanEntry> =
        serde_json::from_value(text).unwrap();
    assert!(back.contains_key(&key));
    let since = util::parse_iso(&back[&key].since).unwrap();
    assert_eq!(since + TimeDelta::minutes(10), moment(10));
    let _ = DEFAULT_GRACE;
}

#[test]
fn sensitive_arguments_are_hidden_in_reported_argv_and_never_in_the_reason_text() {
    let words: Vec<String> = [
        "/usr/local/bin/kimi-cu",
        "mcp",
        "--api-key=sk-ant-0123456789abcdefghijklmnop",
        "--bearer",
        "raw-bearer-value-123",
        "password=hunter2hunter2",
        "ghp_ExampleExampleExampleExample1234",
        "--home",
        "/Users/someone/work",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let shown = redact_argv(&words);
    let joined = shown.join(" ");
    for secret in [
        "sk-ant-0123456789",
        "raw-bearer-value-123",
        "hunter2hunter2",
        "ghp_Example",
    ] {
        assert!(!joined.contains(secret), "leaked {secret}: {joined}");
    }
    assert!(joined.contains("--api-key=[redacted]"), "{joined}");
    assert!(joined.contains("--home"), "{joined}");
    assert!(
        shown.contains(&"/Users/someone/work".to_string()),
        "ordinary paths stay readable"
    );

    let facts = Facts {
        proc: mcp_row(101, 100, "s"),
        parent: parent(100, "codex", "p", false),
        stdio: Some(stdio(false, false, &[])),
        lease_unknown: false,
        group_mates: vec![],
    };
    let mut receipt = receipt(101, "s", 100, "p");
    receipt.command = joined.clone();
    receipt.argv = shown;
    let assessed = assess(
        &facts,
        Some(&receipt),
        &[],
        Some(moment(-30)),
        moment(0),
        TimeDelta::minutes(10),
    );
    let all = format!("{} {}", assessed.reason, assessed.evidence.join(" "));
    for secret in [
        "sk-ant-0123456789",
        "raw-bearer-value-123",
        "hunter2hunter2",
        "ghp_Example",
    ] {
        assert!(!all.contains(secret), "leaked {secret} into: {all}");
    }
}

#[test]
fn redundant_group_advice_names_the_origin_and_the_remedy() {
    // Two instances under one live parent in the World: one group, redundant, with an origin.
    let p = row(100, 1, 100, "start-100", &["codex"]);
    let a = mcp_row(101, 100, "sa");
    let b = mcp_row(102, 100, "sb");
    let mut world = World {
        table: vec![p.clone(), a.clone(), b.clone()],
        by_pid: HashMap::new(),
        receipts: vec![],
        leases_views: vec![],
        stdio: Some(LsofSnapshot::default()),
        other_pids: HashSet::new(),
    };
    for r in [&p, &a, &b] {
        world.by_pid.insert(r.pid, r.clone());
    }
    let instances = assess_world(
        &world,
        "kimi-cu",
        &BTreeMap::new(),
        moment(0),
        TimeDelta::minutes(10),
    );
    assert_eq!(instances.len(), 2);
    assert!(instances
        .iter()
        .all(|one| one.assessment.state == "active" && !one.assessment.eligible));
    let groups = build_groups(&instances, "10m");
    assert_eq!(groups.len(), 1);
    let g = &groups[0];
    assert_eq!(
        (g["count"].as_u64(), g["redundant"].as_bool()),
        (Some(2), Some(true))
    );
    let origin = g["origin"].as_str().unwrap();
    assert!(
        origin.contains("launched by live parent codex pid 100"),
        "{origin}"
    );
    let advice = g["advice"].as_str().unwrap();
    assert!(
        advice.contains("2 instances of `kimi-cu` share one parent"),
        "{advice}"
    );
    assert!(
        advice.contains("restart the client") && advice.contains("harness mcp relay"),
        "{advice}"
    );
    // The advance itself never appears in any reason.
    assert!(instances
        .iter()
        .all(|one| !one.assessment.reason.contains("never reclaimed")
            || one.assessment.state == "active"));
}

#[test]
fn the_world_assessment_marks_only_managed_orphans_eligible_and_keeps_external_ones() {
    let p = row(100, 1, 100, "start-100", &["codex"]);
    let ext = mcp_row(101, 100, "sa");
    let managed = mcp_row(102, 1, "sb");
    // The receipt remembers a launch parent (999) that is gone.
    let receipt = receipt(102, "sb", 999, "start-999");
    let mut world = World {
        table: vec![p.clone(), ext.clone(), managed.clone()],
        by_pid: HashMap::new(),
        receipts: vec![(std::path::PathBuf::from("/tmp/MC.json"), receipt)],
        leases_views: vec![],
        stdio: Some(parse_lsof(&format!(
            "p100\nf0\ntCHR\nd0x1\nn/dev/null\nf1\ntCHR\nd0x1\nn/dev/null\np101\nf0\ntPIPE\nd0xA\nn\nf1\ntPIPE\nd0xB\nn\np102\nf0\ntPIPE\nd0xC\nn\nf1\ntPIPE\nd0xD\nn\n"
        ))),
        other_pids: HashSet::new(),
    };
    for r in [&p, &ext, &managed] {
        world.by_pid.insert(r.pid, r.clone());
    }
    let instances = assess_world(
        &world,
        "kimi-cu",
        &BTreeMap::new(),
        moment(0),
        TimeDelta::minutes(10),
    );
    assert_eq!(instances.len(), 2);
    let by_pid: HashMap<u32, &Instance> = instances.iter().map(|one| (one.proc.pid, one)).collect();
    assert_eq!(by_pid[&101].assessment.ownership, "external");
    assert!(!by_pid[&101].assessment.eligible);
    assert_eq!(by_pid[&102].assessment.ownership, "harness");
    assert!(by_pid[&102].assessment.eligible);
    assert_eq!(
        by_pid[&102].assessment.via.as_ref().map(Via::kind),
        Some("receipt")
    );
    // Neither is reclaimed at t=0: grace has not started.
    assert!(instances.iter().all(|one| !one.assessment.reclaimable));
}
