#!/usr/bin/env python3
"""HOST-106 (#106): synthetic workload, routing simulation, proof gate and report.

The scenario is a deterministic table of jobs with explicit inputs. Local-only totals are
the sum of each job's local time. Routed totals are the end-to-end time the router spends:
pre-flight hashing, transfer out, queue, remote compute, transfer back and local verify for
a remote job; the full local time for a refused job; and wasted remote phases plus local
time for a fallback after a tampered, failed or over-budget attempt.

Run `python3 experiments/host-106/sim.py` for the human table, `--json` for the report.
Standard library only, Python 3.9 compatible, deterministic.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
from dataclasses import dataclass, field
from typing import Dict, List, Optional, Sequence

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from router import (  # noqa: E402
    BENEFIT_BELOW_LOCAL,
    COST_LIMIT_BYTES,
    COST_LIMIT_REQUESTS,
    COST_LIMIT_TIME,
    DATA_BOUNDARY,
    DIGEST_MISMATCH_INPUT,
    DIGEST_MISMATCH_OUTPUT,
    LOCAL_ONLY,
    NO_REMOTE_WORKER,
    NON_EQUIVALENT_OUTPUT,
    PLATFORM_INCOMPATIBLE,
    REFUSALS,
    REMOTE_FAILURE,
    ROUTING_NOT_PROVEN,
    RUNTIME_TIME_LIMIT,
    SECRET_LOCAL,
    SCHEMA,
    Budget,
    DataBoundary,
    InputFile,
    Job,
    Limits,
    Platform,
    Result,
    Tamper,
    Worker,
    build_manifest,
    local_result_digest,
    route_job,
)


def blob(size: int, tag: str) -> bytes:
    """Deterministic synthetic bytes of the requested size."""
    seed = hashlib.sha256(("host106-input/" + tag).encode("utf-8")).digest()
    chunk = b"".join(hashlib.sha256(seed + bytes([i])).digest() for i in range(32))
    return (chunk * (size // len(chunk) + 1))[:size]


def files(tag: str, layout: Sequence[tuple]) -> List[InputFile]:
    """Inputs from `(path, size)` pairs; content is deterministic per tag and path."""
    return [InputFile(path, blob(size, tag + ":" + path)) for path, size in layout]


@dataclass
class Case:
    job: Job
    inputs: List[InputFile]
    tamper: Optional[Tamper] = None
    workers: Optional[List[Worker]] = None
    limits: Optional[Limits] = None
    routing_proven: Optional[bool] = None
    note: str = ""


@dataclass
class Scenario:
    name: str
    local_platform: Platform
    workers: List[Worker]
    boundary: DataBoundary
    limits: Limits
    cases: List[Case] = field(default_factory=list)


def default_scenario() -> Scenario:
    local_platform = Platform("darwin", "arm64", "node-26")
    linux_x64 = Platform("linux", "x86_64", "node-22")
    linux_arm64 = Platform("linux", "arm64", "node-22")
    linux_rust = Platform("linux", "x86_64", "cargo-1.85")

    workers = [
        Worker(
            name="linux-x64-a",
            platform=linux_x64,
            kind="remote",
            rtt_ms=25,
            queue_ms=60,
            bandwidth_bytes_per_ms=20_000,
        ),
        Worker(
            name="linux-arm64-a",
            platform=linux_arm64,
            kind="remote",
            rtt_ms=40,
            queue_ms=15,
            bandwidth_bytes_per_ms=25_000,
        ),
        Worker(
            name="linux-x64-rust",
            platform=linux_rust,
            kind="remote",
            rtt_ms=30,
            queue_ms=100,
            bandwidth_bytes_per_ms=20_000,
        ),
    ]

    allowed = ("src/**", "docs/**", "rust/**", "tests/**")
    boundary = DataBoundary(allowed_paths=allowed)

    limits = Limits(max_bytes=40_000_000, max_seconds=40, max_requests=6)

    cases: List[Case] = []

    # 1-6: eligible portable jobs that consume the request budget.
    cases.append(
        Case(
            job=Job("frontend-build", local_ms=4200, remote_ms=1500, output_bytes=900_000,
                    requires_toolchain=("node-22",)),
            inputs=files("frontend-build", [("src/web/%02d.js" % i, 250_000) for i in range(12)]),
            note="12 public files, 3 MB in, 900 KB out, portable",
        )
    )
    cases.append(
        Case(
            job=Job("rust-unit", local_ms=30000, remote_ms=7800, output_bytes=300_000,
                    requires_toolchain=("cargo-1.85",)),
            inputs=files("rust-unit", [("rust/src/%02d.rs" % i, 150_000) for i in range(8)]),
            note="Rust unit tests on the cargo-1.85 worker",
        )
    )
    cases.append(
        Case(
            job=Job("lint-check", local_ms=900, remote_ms=320, output_bytes=20_000,
                    requires_toolchain=("node-22",)),
            inputs=files("lint-check", [("src/a.ts", 16_000), ("src/b.ts", 14_000)]),
            note="small job that still beats local after transfer and queue",
        )
    )
    authorized = files("secret-authorized-build", [("src/app.ts", 120_000), (".env", 2_000)])
    boundary.authorize_secret(".env", authorized[1].data)
    cases.append(
        Case(
            job=Job("secret-authorized-build", local_ms=6000, remote_ms=2000, output_bytes=150_000,
                    requires_toolchain=("node-22",)),
            inputs=authorized,
            note="secret .env explicitly authorized for this exact content digest",
        )
    )
    cases.append(
        Case(
            job=Job("docs-generate", local_ms=8000, remote_ms=1500, output_bytes=400_000,
                    requires_toolchain=("node-22",)),
            inputs=files("docs-generate", [("docs/big-%02d.md" % i, 4_000_000) for i in range(5)]),
            note="20 MB public transfer each way still wins",
        )
    )
    cases.append(
        Case(
            job=Job("asset-compile", local_ms=2600, remote_ms=900, output_bytes=1_200_000,
                    requires_toolchain=("node-22",)),
            inputs=files("asset-compile", [("src/assets/%d.png" % i, 150_000) for i in range(4)]),
            note="1.2 MB output returned and verified",
        )
    )

    # 7: request budget exhausted after six remote jobs.
    cases.append(
        Case(
            job=Job("many-requests", local_ms=9000, remote_ms=1500, output_bytes=100_000,
                    requires_toolchain=("node-22",)),
            inputs=files("many-requests", [("src/many.ts", 50_000)]),
            note="seventh request exceeds max_requests=6",
        )
    )
    # 8: secret not authorized.
    cases.append(
        Case(
            job=Job("secret-deploy", local_ms=5000, remote_ms=1200, output_bytes=80_000,
                    requires_toolchain=("node-22",)),
            inputs=files("secret-deploy", [("src/deploy.ts", 60_000)] + [(".env.production", 1_500)]),
            note=".env.production is secret and has no explicit authorization",
        )
    )
    # 9: private data.
    cases.append(
        Case(
            job=Job("private-pii-export", local_ms=7000, remote_ms=1800, output_bytes=90_000,
                    requires_toolchain=("node-22",)),
            inputs=files("private-pii", [("src/export.ts", 40_000), ("private/pii/customers.csv", 300_000)]),
            note="private/pii is never allowed off the machine",
        )
    )
    # 10: public-classified but not on the allow-list.
    cases.append(
        Case(
            job=Job("unlisted-path", local_ms=4000, remote_ms=1000, output_bytes=50_000,
                    requires_toolchain=("node-22",)),
            inputs=files("unlisted", [("other/notes.txt", 12_000)]),
            note="not under any allow-listed path",
        )
    )
    # 11: platform-sensitive arm64 native build; no remote worker has node-26.
    cases.append(
        Case(
            job=Job("native-arm64-addon", local_ms=12000, remote_ms=3000, output_bytes=200_000,
                    requires_toolchain=("node-26",), platform_sensitive=True),
            inputs=files("native-addon", [("src/native/addon.c", 90_000)]),
            note="platform-sensitive output needs the local darwin/arm64/node-26 platform",
        )
    )
    # 12: wrong OS.
    cases.append(
        Case(
            job=Job("windows-only-tool", local_ms=3000, remote_ms=800, output_bytes=40_000,
                    requires_os=("windows",), requires_toolchain=("node-22",)),
            inputs=files("windows", [("src/win.ps1", 20_000)]),
            note="requires Windows",
        )
    )
    # 13: bytes limit.
    cases.append(
        Case(
            job=Job("huge-input", local_ms=60000, remote_ms=9000, output_bytes=300_000,
                    requires_toolchain=("node-22",)),
            inputs=files("huge-input", [("src/web/huge.bin", 45_000_000)]),
            limits=Limits(max_bytes=40_000_000),
            note="45 MB input exceeds max_bytes=40 MB",
        )
    )
    # 14: pre-flight time limit.
    cases.append(
        Case(
            job=Job("slow-remote-job", local_ms=300000, remote_ms=45000, output_bytes=100_000,
                    requires_toolchain=("node-22",)),
            inputs=files("slow-job", [("src/slow.ts", 80_000)]),
            limits=Limits(max_seconds=40),
            note="estimated 45 s remote compute exceeds max_seconds=40",
        )
    )
    # 15: queue makes remote slower than local.
    busy = Worker("linux-x64-busy", linux_x64, "remote", rtt_ms=25, queue_ms=4000,
                  bandwidth_bytes_per_ms=20_000)
    cases.append(
        Case(
            job=Job("busy-queue-job", local_ms=1000, remote_ms=300, output_bytes=30_000,
                    requires_toolchain=("node-22",)),
            inputs=files("busy-queue", [("src/queue.ts", 40_000)]),
            workers=[busy],
            limits=Limits(),
            note="4 s queue makes the remote estimate slower than local",
        )
    )
    # 16: tiny job, overhead dominates.
    cases.append(
        Case(
            job=Job("tiny-job", local_ms=30, remote_ms=10, output_bytes=1_000,
                    requires_toolchain=("node-22",)),
            inputs=files("tiny", [("src/tiny.ts", 1_000)]),
            limits=Limits(),
            note="remote overhead exceeds a 30 ms local job",
        )
    )
    # 17: job marked local-only.
    cases.append(
        Case(
            job=Job("local-only-job", local_ms=2500, remote_ms=700, local_only=True,
                    requires_toolchain=("node-22",)),
            inputs=files("local-only", [("src/local.ts", 10_000)]),
            limits=Limits(),
            note="job is marked local_only",
        )
    )
    # 18: tampered input refused on receiver before execution.
    cases.append(
        Case(
            job=Job("tampered-input", local_ms=20000, remote_ms=4000, output_bytes=100_000,
                    requires_toolchain=("node-22",)),
            inputs=files("tampered-input", [("src/tamper.ts", 200_000)]),
            tamper=Tamper(corrupt_input=True),
            limits=Limits(),
            note="one input byte flipped in transit; receiver digest differs",
        )
    )
    # 19: tampered output rejected on local verification.
    cases.append(
        Case(
            job=Job("tampered-output", local_ms=20000, remote_ms=4000, output_bytes=100_000,
                    requires_toolchain=("node-22",)),
            inputs=files("tampered-output", [("src/tamper-out.ts", 200_000)]),
            tamper=Tamper(corrupt_output=True),
            limits=Limits(),
            note="returned output bytes differ from the reported digest",
        )
    )
    # 20: remote worker crashes.
    cases.append(
        Case(
            job=Job("remote-crash", local_ms=18000, remote_ms=3500, output_bytes=80_000,
                    requires_toolchain=("node-22",)),
            inputs=files("remote-crash", [("src/crash.ts", 100_000)]),
            tamper=Tamper(fail=True),
            limits=Limits(),
            note="worker fails without output; local fallback runs",
        )
    )
    # 21: worker much slower than advertised; the runtime limit catches it.
    bursty = Worker("linux-x64-bursty", linux_x64, "remote", rtt_ms=10, queue_ms=0,
                    bandwidth_bytes_per_ms=20_000, unexpected_ms=60_000)
    cases.append(
        Case(
            job=Job("runtime-overrun", local_ms=300000, remote_ms=1000, output_bytes=100_000,
                    requires_toolchain=("node-22",)),
            inputs=files("runtime-overrun", [("src/overrun.ts", 50_000)]),
            workers=[bursty],
            limits=Limits(max_seconds=40),
            note="pre-flight estimate ~1 s, actual 61 s exceeds the 40 s limit",
        )
    )
    # 22: worker output is self-consistent but not equivalent to the local output.
    cases.append(
        Case(
            job=Job("environment-drift", local_ms=15000, remote_ms=3000, output_bytes=90_000,
                    requires_toolchain=("node-22",)),
            inputs=files("environment-drift", [("src/drift.ts", 70_000)]),
            tamper=Tamper(drifted_output=True),
            limits=Limits(),
            note="remote output digest differs from the local-only digest",
        )
    )
    # 23: routing unproven: everything stays local.
    cases.append(
        Case(
            job=Job("unproven-job", local_ms=9000, remote_ms=1500, output_bytes=90_000,
                    requires_toolchain=("node-22",)),
            inputs=files("unproven", [("src/unproven.ts", 40_000)]),
            limits=Limits(),
            routing_proven=False,
            note="routing disabled until the proof passes",
        )
    )
    return Scenario(
        name="host106-default",
        local_platform=local_platform,
        workers=workers,
        boundary=boundary,
        limits=limits,
        cases=cases,
    )


@dataclass
class CaseOutcome:
    label: str
    result: Result
    local_only_ms: int
    local_only_digest: str
    note: str

    def as_dict(self) -> dict:
        out = self.result.as_dict()
        out["case"] = self.label
        out["note"] = self.note
        out["local_only_ms"] = self.local_only_ms
        out["saved_ms"] = self.local_only_ms - self.result.total_ms
        return out


def run_case(scenario: Scenario, case: Case, budget: Budget) -> CaseOutcome:
    workers = case.workers if case.workers is not None else scenario.workers
    limits = case.limits if case.limits is not None else scenario.limits
    proven = True if case.routing_proven is None else case.routing_proven
    result = route_job(
        job=case.job,
        inputs=case.inputs,
        boundary=scenario.boundary,
        local_platform=scenario.local_platform,
        workers=workers,
        limits=limits,
        budget=budget,
        routing_proven=proven,
        tamper=case.tamper,
    )
    manifest = build_manifest(case.inputs)
    local_only_digest = local_result_digest(case.job, case.inputs, scenario.local_platform)
    return CaseOutcome(
        label=case.job.name,
        result=result,
        local_only_ms=case.job.local_ms,
        local_only_digest=local_only_digest,
        note=case.note,
    )


def simulate(scenario: Optional[Scenario] = None, routing_proven: bool = True) -> dict:
    """Run every case once with a shared budget and build the report."""
    scenario = scenario or default_scenario()
    budget = Budget()
    outcomes: List[CaseOutcome] = []
    for case in scenario.cases:
        if routing_proven is False:
            case = Case(
                job=case.job,
                inputs=case.inputs,
                tamper=None,
                workers=case.workers,
                limits=case.limits,
                routing_proven=False,
                note=case.note,
            )
        outcomes.append(run_case(scenario, case, budget))

    rows = [outcome.as_dict() for outcome in outcomes]
    eligible = [row for row in rows if row["route"] == "remote"]
    refused = [row for row in rows if row["route"] != "remote"]
    by_refusal: Dict[str, List[str]] = {}
    for row in refused:
        by_refusal.setdefault(row["refusal"] or "unnamed", []).append(row["job"])

    local_total = sum(row["local_only_ms"] for row in rows)
    routed_total = sum(row["total_ms"] for row in rows)
    remote_bytes_out = sum(row["bytes_out"] for row in rows)
    remote_bytes_back = sum(row["bytes_back"] for row in rows)
    queue_total = sum(row["queue_ms"] for row in rows)
    transfer_total = sum(row["transfer_out_ms"] + row["transfer_back_ms"] for row in rows)
    remote_compute_total = sum(row["remote_compute_ms"] for row in rows)
    local_compute_total = sum(row["local_compute_ms"] for row in rows)
    eligible_local = sum(row["local_only_ms"] for row in eligible)
    eligible_routed = sum(row["total_ms"] for row in eligible)
    after_attempt = [
        row
        for row in rows
        if row["route"] == "local-fallback" and row["bytes_out"] > 0
    ]
    fallback_extra_ms = sum(row["total_ms"] - row["local_only_ms"] for row in after_attempt)
    before_attempt = [
        row for row in rows if row["route"] == "local-fallback" and row["bytes_out"] == 0
    ]
    equivalent_all = all(row["equivalent"] for row in rows)

    report = {
        "schema": SCHEMA,
        "scenario": scenario.name,
        "local_platform": scenario.local_platform.label(),
        "workers": [
            {
                "name": w.name,
                "platform": w.platform.label(),
                "rtt_ms": w.rtt_ms,
                "queue_ms": w.queue_ms,
                "bandwidth_bytes_per_ms": w.bandwidth_bytes_per_ms,
            }
            for w in scenario.workers
        ],
        "limits": {
            "max_bytes": scenario.limits.max_bytes,
            "max_seconds": scenario.limits.max_seconds,
            "max_requests": scenario.limits.max_requests,
        },
        "boundary": {
            "allowed_paths": list(scenario.boundary.allowed_paths),
            "secret_authorizations": list(scenario.boundary.secret_authorizations.keys()),
        },
        "cases": rows,
        "summary": {
            "cases": len(rows),
            "eligible": len(eligible),
            "refused": len(refused),
            "refused_before_attempt": len(before_attempt),
            "fell_back_after_attempt": len(after_attempt),
            "refused_by": {key: sorted(value) for key, value in sorted(by_refusal.items())},
            "equivalent": equivalent_all,
            "local_only_total_ms": local_total,
            "routed_total_ms": routed_total,
            "saved_ms": local_total - routed_total,
            "speedup": round(local_total / routed_total, 3) if routed_total else None,
            "eligible_local_ms": eligible_local,
            "eligible_routed_ms": eligible_routed,
            "eligible_saved_ms": eligible_local - eligible_routed,
            "eligible_speedup": round(eligible_local / eligible_routed, 3) if eligible_routed else None,
            "fallback_extra_ms": fallback_extra_ms,
            "remote_jobs_faster_than_local": all(
                row["total_ms"] < row["local_only_ms"] for row in eligible
            ),
            "bytes_out": remote_bytes_out,
            "bytes_back": remote_bytes_back,
            "transfer_ms": transfer_total,
            "queue_ms": queue_total,
            "remote_compute_ms": remote_compute_total,
            "local_compute_ms": local_compute_total,
        },
        "refusal_codes": list(REFUSALS),
    }
    return report


# --- proof before enabling routing ------------------------------------------------------------


def prove_routing(scenario: Optional[Scenario] = None) -> dict:
    """Prove local fallback, result provenance and equivalent outputs before enabling routing.

    Runs the proof checks on synthetic stand-ins:
      * fallback: a failed attempt and a tampered input both end on the local worker with
        a named refusal and the local-only output digest;
      * provenance: every case records worker, input digest, output digest and timings;
      * equivalence: every case's output digest equals the local-only run's digest;
      * boundaries: secret, private and platform-incompatible cases are refused.
    """
    scenario = scenario or default_scenario()
    report = simulate(scenario)
    rows = report["cases"]

    def row(name: str) -> dict:
        return next(item for item in rows if item["job"] == name)

    failed = row("remote-crash")
    tampered_in = row("tampered-input")
    tampered_out = row("tampered-output")
    fallback_ok = (
        failed["route"] == "local-fallback"
        and failed["refusal"] == REMOTE_FAILURE
        and failed["equivalent"]
        and tampered_in["route"] == "local-fallback"
        and tampered_in["refusal"] == DIGEST_MISMATCH_INPUT
        and tampered_in["equivalent"]
        and tampered_out["route"] == "local-fallback"
        and tampered_out["refusal"] == DIGEST_MISMATCH_OUTPUT
        and tampered_out["equivalent"]
    )
    provenance_fields = (
        "worker",
        "worker_platform",
        "input_digest",
        "output_digest",
        "local_output_digest",
        "total_ms",
        "route",
        "refusal",
        "bytes_out",
        "bytes_back",
        "transfer_out_ms",
        "queue_ms",
        "remote_compute_ms",
        "local_compute_ms",
        "transfer_back_ms",
        "verify_ms",
    )
    def provenance_row(item: dict) -> bool:
        if not all(field in item for field in provenance_fields):
            return False
        if len(item["input_digest"]) != 64 or len(item["output_digest"]) != 64:
            return False
        if item["route"] == "remote":
            return item["worker"] != "local" and item["refusal"] is None and item["total_ms"] > 0
        return item["worker"] == "local" and item["total_ms"] > 0

    provenance_ok = all(provenance_row(item) for item in rows)
    equivalence_ok = all(item["equivalent"] for item in rows) and report["summary"]["equivalent"]
    drift = row("environment-drift")
    equivalence_refusal_ok = (
        drift["route"] == "local-fallback"
        and drift["refusal"] == NON_EQUIVALENT_OUTPUT
        and drift["equivalent"]
    )
    boundary_ok = (
        row("secret-deploy")["refusal"] == SECRET_LOCAL
        and row("private-pii-export")["refusal"] == DATA_BOUNDARY
        and row("unlisted-path")["refusal"] == DATA_BOUNDARY
        and row("native-arm64-addon")["refusal"] == PLATFORM_INCOMPATIBLE
        and row("windows-only-tool")["refusal"] == PLATFORM_INCOMPATIBLE
    )
    cost_ok = (
        row("huge-input")["refusal"] == COST_LIMIT_BYTES
        and row("slow-remote-job")["refusal"] == COST_LIMIT_TIME
        and row("many-requests")["refusal"] == COST_LIMIT_REQUESTS
        and row("runtime-overrun")["refusal"] == RUNTIME_TIME_LIMIT
    )
    proof = {
        "fallback": fallback_ok,
        "provenance": provenance_ok,
        "equivalence": equivalence_ok,
        "boundaries": boundary_ok,
        "cost_limits": cost_ok,
        "non_equivalent_output_refused": equivalence_refusal_ok,
    }
    proof["passed"] = all(proof.values())
    return proof


def refusal_report(scenario: Optional[Scenario] = None) -> dict:
    """The named refusal situations this model proves, each with its case outcome."""
    scenario = scenario or default_scenario()
    outcomes = {report_row["job"]: report_row for report_row in simulate(scenario)["cases"]}
    wanted = [
        ("secret in inputs", ["secret-deploy"]),
        ("secret explicitly authorized", ["secret-authorized-build"]),
        ("private data", ["private-pii-export"]),
        ("path outside the allow-list", ["unlisted-path"]),
        ("incompatible platform", ["native-arm64-addon", "windows-only-tool"]),
        ("output not equivalent to local", ["environment-drift"]),
        ("digest mismatch on input", ["tampered-input"]),
        ("digest mismatch on output", ["tampered-output"]),
        ("cost over limit: bytes", ["huge-input"]),
        ("cost over limit: time", ["slow-remote-job"]),
        ("cost over limit: requests", ["many-requests"]),
        ("runtime time over limit", ["runtime-overrun"]),
        ("remote failure", ["remote-crash"]),
        ("remote not worth it", ["busy-queue-job", "tiny-job"]),
        ("local only", ["local-only-job"]),
        ("routing not proven", ["unproven-job"]),
    ]
    return {
        "schema": SCHEMA,
        "situations": [
            {
                "situation": name,
                "jobs": [
                    {
                        "job": job,
                        "route": outcomes[job]["route"],
                        "refusal": outcomes[job]["refusal"],
                        "equivalent": outcomes[job]["equivalent"],
                    }
                    for job in jobs
                ],
            }
            for name, jobs in wanted
        ],
    }


def human_table(report: dict) -> str:
    lines = []
    lines.append(
        "HOST-106 synthetic workload: local-only vs routed end-to-end time (all simulated, ms)"
    )
    lines.append(
        "route=remote: preflight+transfer out+queue+remote compute+transfer back+verify; "
        "local-fallback: attempted remote phases already paid + local compute; local: local compute"
    )
    lines.append(
        "%-24s %-13s %-14s %9s %9s %9s %8s %6s  %s"
        % ("case", "route", "worker", "local_ms", "routed_ms", "saved_ms", "bytes", "eq", "refusal")
    )
    for row in report["cases"]:
        nbytes = row["bytes_out"] + row["bytes_back"]
        lines.append(
            "%-24s %-13s %-14s %9d %9d %9d %8d %6s  %s"
            % (
                row["job"],
                row["route"],
                row["worker"],
                row["local_only_ms"],
                row["total_ms"],
                row["saved_ms"],
                nbytes,
                "yes" if row["equivalent"] else "NO",
                row["refusal"] or "",
            )
        )
    summary = report["summary"]
    lines.append("")
    lines.append(
        "cases=%d eligible=%d refused=%d (before attempt %d, fell back after attempt %d) equivalent=%s"
        % (
            summary["cases"],
            summary["eligible"],
            summary["refused"],
            summary["refused_before_attempt"],
            summary["fell_back_after_attempt"],
            str(summary["equivalent"]).lower(),
        )
    )
    lines.append(
        "eligible jobs: local=%d ms  routed=%d ms  saved=%d ms  speedup=%.3fx"
        % (
            summary["eligible_local_ms"],
            summary["eligible_routed_ms"],
            summary["eligible_saved_ms"],
            summary["eligible_speedup"],
        )
    )
    lines.append(
        "all cases incl. adversarial fallback: local-only total=%d ms  routed total=%d ms  delta=%+d ms  speedup=%.3fx"
        % (
            summary["local_only_total_ms"],
            summary["routed_total_ms"],
            -summary["saved_ms"],
            summary["speedup"],
        )
    )
    lines.append(
        "remote bytes out=%d back=%d  transfer=%d ms  queue=%d ms  remote compute=%d ms  local compute=%d ms"
        % (
            summary["bytes_out"],
            summary["bytes_back"],
            summary["transfer_ms"],
            summary["queue_ms"],
            summary["remote_compute_ms"],
            summary["local_compute_ms"],
        )
    )
    lines.append(
        "refused by: "
        + ", ".join("%s=%d" % (k, len(v)) for k, v in summary["refused_by"].items())
    )
    return "\n".join(lines)


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="HOST-106 remote routing simulator (offline)")
    parser.add_argument("--json", action="store_true", help="machine-readable report")
    parser.add_argument("--refusals", action="store_true", help="named refusal situations")
    parser.add_argument("--proof", action="store_true", help="proof-before-enabling routing")
    args = parser.parse_args(argv)
    if args.proof:
        print(json.dumps(prove_routing(), indent=2, sort_keys=True))
        return 0
    if args.refusals:
        print(json.dumps(refusal_report(), indent=2, sort_keys=True))
        return 0
    report = simulate()
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        print(human_table(report))
    return 0


if __name__ == "__main__":
    sys.exit(main())
