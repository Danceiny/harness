#!/usr/bin/env python3
"""RSI-015 (#90): put one real pending case through the timing policy as it stands.

Unlike `demo.py`, whose queue entries and timing cases are synthetic samples, a case under
`cases/` is a **real** pending decision: here, round 2 of the RSI-002 comparison
(`experiments/rsi-002`), the next spend issue #22's three-round loop would reserve. Nothing about
the case is invented: the hypothesis, the budget, the timeout and the runs per arm are the ones
`experiments/rsi-002/README.md` recorded as its next hypothesis, and every number in the evidence
is recomputed here from the frozen round-1 report, read-only.

What is real: the local `harness` binary (`evolve queue --timing`, `economics round`,
`economics reconcile`) in a scratch HARNESS_HOME, the policy selection, and the arithmetic over
`experiments/rsi-002/results/report.json`. What is not run: the comparison itself. No model is
called, no money is spent, nothing is reserved, and the frozen report is checked to be unchanged.

Usage: python3 experiments/rsi-015/case.py [--case DIR] [--out DIR] [--binary PATH]
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
sys.path.insert(0, str(HERE))

import policy  # noqa: E402

CASE_SCHEMA = "harness.rsi015.case.result/v1"


def load(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def write_json(path, value):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


class Harness:
    """The real binary in a scratch home: no journal, so the live queue is genuinely empty."""

    def __init__(self, binary, home, user_home, now):
        self.binary = str(binary)
        self.home = Path(home)
        self.env = dict(os.environ)
        self.env.update({"HOME": str(user_home), "HARNESS_HOME": str(home), "HARNESS_NOW": now})
        self.env.pop("HARNESS_SESSION", None)

    def json_call(self, *args):
        proc = subprocess.run([self.binary, *[str(a) for a in args]], env=self.env,
                              cwd=str(self.home.parent), capture_output=True, text=True, timeout=120)
        try:
            return proc.returncode, json.loads(proc.stdout), proc.stderr
        except ValueError:
            return proc.returncode, None, proc.stderr or proc.stdout


def reconcile_snapshot(kern, econ_round):
    code, doc, err = kern.json_call("economics", "reconcile", "--round", econ_round, "--json")
    if code != 0 or not isinstance(doc, dict):
        return {"error": err.strip() or "exit %d" % code}
    rsi = next((s for s in doc.get("sessions") or [] if s.get("session") == "rsi"), {})
    return {
        "round": doc.get("round"),
        "capped": doc.get("capped"),
        "token_cap": doc.get("token_cap"),
        "cost_ceiling_micro": doc.get("cost_ceiling_micro"),
        "committed_tokens": doc.get("committed_tokens"),
        "committed_cost_micro": doc.get("committed_cost_micro"),
        "held_tokens": doc.get("held_tokens"),
        "held_cost_micro": doc.get("held_cost_micro"),
        "reserved_calls": doc.get("reserved_calls"),
        "settled_calls": doc.get("settled_calls"),
        "effective_deliveries": doc.get("effective_deliveries"),
        "sessions": [
            {"session": s.get("session"), "token_cap": s.get("token_cap"),
             "cost_ceiling_micro": s.get("cost_ceiling_micro"),
             "committed_tokens": s.get("committed_tokens"),
             "committed_cost_micro": s.get("committed_cost_micro")}
            for s in (doc.get("sessions") or [])
        ],
        "calls": doc.get("calls") or [],
    }


def evidence_from_frozen_report(report, protocol):
    """Every number the decision rests on, recomputed from the frozen round-1 report.

    Offline arithmetic over `experiments/rsi-002/results/report.json`: no model call, no money.
    """
    runs = {}
    for run in report["runs"]:
        runs.setdefault(run["arm"], []).append(run)
    timeout_s = float(protocol["wall_timeout_s"])
    proposed = float(protocol["proposed_budget_usd"])

    degraded = [
        {
            "run": run["run"],
            "cost_usd": round(run["cost_usd"], 4),
            "wall_s": round(run["wall_s"], 1),
            "timed_out": run["timed_out"],
            "burn_usd_per_s": round(run["cost_usd"] / run["wall_s"], 6),
            "budget_needed_for_timeout_usd": round(run["cost_usd"] / run["wall_s"] * timeout_s, 4),
        }
        for run in sorted(runs["degraded"], key=lambda r: r["run"])
    ]
    needed = max(row["budget_needed_for_timeout_usd"] for row in degraded)
    mean = lambda values: sum(values) / len(values)  # noqa: E731
    arm_cost = {arm: round(mean([r["cost_usd"] for r in rs]), 4) for arm, rs in runs.items()}
    # At a raised cap a degraded run stops on the wall clock instead of the budget, so it spends
    # more than round 1 recorded: whichever of the two binds first.
    degraded_at_cap = [min(proposed, row["budget_needed_for_timeout_usd"]) for row in degraded]
    per_round_run = arm_cost["baseline"] + arm_cost["candidate"] + mean(degraded_at_cap)
    full_rerun = {str(n): round(n * per_round_run, 2) for n in protocol["runs_per_arm"]}
    probe = round(2 * arm_cost["baseline"] + sum(degraded_at_cap), 2)

    band = report["noise"]["cost_usd"]
    width = round(band["max"] - band["min"], 4)
    known_fix = next(c for c in report["comparisons"] if c["id"] == "known-fix")
    cost_metric = next(m for m in known_fix["metrics"] if m["metric"] == "cost_usd")
    delta = abs(cost_metric["delta"])

    tokens_per_usd = round(sum(r["tokens_total"] for r in report["runs"])
                           / sum(r["cost_usd"] for r in report["runs"]))

    return {
        "source": protocol["frozen_report"],
        "source_plan_sha256": report["plan_sha256"],
        "method": "offline arithmetic over the frozen round-1 report; no model call, no spend",
        "clause_a_timeout": {
            "claim": "at a raised budget the degraded arm produces at least one timed_out",
            "wall_timeout_s": timeout_s,
            "runs": degraded,
            "budget_needed_for_timeout_usd": needed,
            "proposed_budget_usd": proposed,
            "margin_at_proposed_budget": round(proposed / needed, 3),
            "verdict": "reachable but under-specified" if proposed > needed else "unreachable as specified",
            "detail": (
                "the worst observed burn is %.6f USD/s, so a run needs %.4f USD to stay alive to the "
                "%.0f s timeout; the proposed %.2f USD leaves %.1f%% margin on a two-run estimate of the "
                "burn rate, and a run %.1f%% hotter hits the budget again and reports timed_out 0"
                % (max(row["burn_usd_per_s"] for row in degraded), needed, timeout_s, proposed,
                   (proposed / needed - 1) * 100, (proposed / needed - 1) * 100)
            ),
        },
        "clause_b_noise_band": {
            "claim": "more runs per arm move known-fix's cost difference out of the A/A noise band",
            "estimator": "rust/src/rsi_compare.rs: the band is range_of() over the A/A arm's runs "
                         "(max - min) and within-noise compares |delta of the means| with that width",
            "aa_band_usd": {"min": band["min"], "max": band["max"], "width": width},
            "known_fix_delta_usd": cost_metric["delta"],
            "band_must_fall_below_usd": delta,
            "required_shrink_ratio": round(delta / width, 4),
            "verdict": "unreachable by adding runs",
            "detail": (
                "the band is a sample range, which does not shrink as runs are added to the arm and whose "
                "expectation rises with the number of runs; clause b needs the band to fall from %.4f to "
                "below %.4f USD (%.1f%% of its observed width), which more runs per arm cannot do. Only a "
                "different estimator (a confidence interval of the difference of the means, say) or a less "
                "variable baseline can move it, and the runner exposes no seed or temperature."
                % (width, delta, delta / width * 100)
            ),
        },
        "cost": {
            "quoted_usd": protocol["quoted_cost_usd"],
            "arm_mean_cost_usd_round1": arm_cost,
            "degraded_mean_cost_at_proposed_budget_usd": round(mean(degraded_at_cap), 4),
            "full_rerun_usd_by_runs_per_arm": full_rerun,
            "only_degraded_probe_usd": probe,
            "tokens_per_usd_round1": tokens_per_usd,
            "detail": (
                "the quoted %s USD prices the re-run at round 1's per-run cost, but round 1's degraded runs "
                "were cut short by the 1.50 USD budget; at %.2f USD they run to the timeout instead, so the "
                "same parameters cost %s USD, above the quote. Clause a alone needs no A/A estimate: "
                "`rsi compare --only degraded` keeps baseline and degraded only, two runs each, about "
                "%.2f USD."
                % (protocol["quoted_cost_usd"], proposed,
                   "-".join(str(full_rerun[str(n)]) for n in protocol["runs_per_arm"]), probe)
            ),
        },
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description="RSI-015: one real pending case through the policy")
    parser.add_argument("--case", default=str(HERE / "cases" / "rsi-002-round-2"))
    parser.add_argument("--out", default="")
    parser.add_argument("--binary", default=os.environ.get("HARNESS_BIN") or str(REPO / "target" / "debug" / "harness"))
    args = parser.parse_args(argv)

    binary = Path(args.binary)
    if not binary.is_file():
        print("harness binary not found at %s; build it with cargo build --locked --bin harness" % binary,
              file=sys.stderr)
        return 1
    case_dir = Path(args.case)
    out = Path(args.out) if args.out else HERE / "results" / "cases" / case_dir.name
    protocol = load(case_dir / "protocol.json")
    mapping = load(case_dir / "mapping.json")
    timing = load(case_dir / "timing.json")
    now = protocol["now"]
    econ_round = protocol["economics_round"]
    model = protocol["model"]

    frozen = REPO / protocol["frozen_report"]
    frozen_before = digest(frozen)
    report = load(frozen)

    gaps = policy.validate_mapping(mapping)
    if gaps:
        print("not ok - the case mapping is invalid: %s" % "; ".join(gaps), file=sys.stderr)
        return 1

    scratch = Path(tempfile.mkdtemp(prefix="rsi015-case-"))
    try:
        home, user_home = scratch / "harness", scratch / "user"
        user_home.mkdir(parents=True)
        home.mkdir(parents=True)
        kern = Harness(binary, home, user_home, now)

        # The real queue of a home with no journal: genuinely empty, so the only candidate is the
        # standalone external:* study the mapping names.
        code, plain, err = kern.json_call("evolve", "queue", "--json")
        if code != 0 or not isinstance(plain, dict):
            raise SystemExit("evolve queue --json failed: %s" % err.strip())

        # The real #86 decision, from the real binary, for the case this file declares.
        tpath = scratch / "timing.json"
        write_json(tpath, timing)
        code, queue_doc, err = kern.json_call("evolve", "queue", "--timing", str(tpath), "--json")
        if code != 0 or not isinstance(queue_doc, dict):
            raise SystemExit("evolve queue --timing failed: %s" % err.strip())
        decisions = {row["id"]: row for row in (queue_doc.get("timing") or {}).get("decisions") or []}

        # The real ledger. The owner has set no absolute caps for this work, so the round is
        # uncapped: the policy may only replay offline against it.
        code, created, err = kern.json_call("economics", "round", "--id", econ_round, "--uncapped", "--json")
        if code != 0 or not isinstance(created, dict):
            raise SystemExit("economics round --uncapped failed: %s" % err.strip())
        reconcile = reconcile_snapshot(kern, econ_round)

        decision = policy.select(
            queue_doc, "", mapping, gaps, {}, reconcile,
            {"paused": False},
            {"parent": "rsi-002-round-1", "match": True,
             "parent_next_hypothesis": mapping["candidates"][0]["plan"]["hypothesis"]},
            {}, policy.empty_deferral_state(), [], now, model=model,
            timing_cases=policy.explicit_case_ids(timing),
        )

        # What the policy could not decide, measured rather than asserted: a second, capped round
        # of the same shape isolates the gates the authorization check returns before.
        probe_round = econ_round + "-capped-probe"
        code, _, err = kern.json_call("economics", "round", "--id", probe_round,
                                      "--tokens", "40000000", "--cost", "40", "--json")
        if code != 0:
            raise SystemExit("economics round (capped probe) failed: %s" % err.strip())
        capped = reconcile_snapshot(kern, probe_round)
        reserve_tokens = mapping["candidates"][0]["plan"]["reserve_tokens"]
        pilot = decisions["external:rsi-002-round-2"].get("pilot")
        ok_uncapped, why_uncapped, detail_uncapped = policy.budget_check(reconcile, model, reserve_tokens, pilot=pilot)
        ok_capped, why_capped, detail_capped = policy.budget_check(capped, model, reserve_tokens, pilot=pilot)
        limits = {
            "note": "policy.budget_check called directly on real ledger output, to show what the "
                    "authorization gate returns before the policy ever reaches",
            "pilot_as_the_binary_reports_it": pilot,
            "against_the_real_uncapped_round": {"ok": ok_uncapped, "reason": why_uncapped, "detail": detail_uncapped},
            "against_a_capped_round_of_the_same_shape": {"ok": ok_capped, "reason": why_capped, "detail": detail_capped},
            "finding": "the zero-cost offline pilot this case needs cannot be expressed: "
                       "harness.rsi015.policy/v1 requires plan.reserve_tokens >= 1 and budget_check "
                       "requires pilot.max_tokens >= 1, so a pilot that spends nothing is refused as "
                       "pilot_invalid even on a capped round. A gap in the policy, not missing evidence.",
        }

        reserved = len(reconcile.get("calls") or []) + int(reconcile.get("reserved_calls") or 0)
        result = {
            "schema": CASE_SCHEMA,
            "case_id": protocol["case_id"],
            "kind": protocol["kind"],
            "at": now,
            "issue": protocol["issue"],
            "live_queue": {"ranked": plain.get("ranked") or [], "exploration": plain.get("exploration") or [],
                           "reopened": plain.get("reopened") or []},
            "timing_decision": {
                k: decisions["external:rsi-002-round-2"].get(k)
                for k in ("id", "decision", "reason", "next", "authorization", "signal", "latest_start")
            },
            "table_decision": {
                "zh": "先试",
                "en": "pilot",
                "from": "harness evolve queue --timing (rust/src/evolve/timing.rs), the real binary",
            },
            "policy_outcome": decision["outcome"],
            "policy_detail": decision.get("detail", ""),
            "reserved_or_dispatched": reserved,
            "decision": decision,
            "reconcile": reconcile,
            "policy_limits": limits,
            "evidence": evidence_from_frozen_report(report, protocol),
        }
        write_json(out / "decision.json", result)
    finally:
        import shutil
        shutil.rmtree(scratch, ignore_errors=True)

    if digest(frozen) != frozen_before:
        print("not ok - the frozen round-1 report changed", file=sys.stderr)
        return 1

    expect = protocol["expect"]
    problems = []
    if result["timing_decision"]["decision"] != expect["timing_decision"]:
        problems.append("timing decision is %r, expected %r" % (result["timing_decision"]["decision"],
                                                                expect["timing_decision"]))
    if result["policy_outcome"] != expect["policy_outcome"]:
        problems.append("policy outcome is %r, expected %r" % (result["policy_outcome"], expect["policy_outcome"]))
    if bool(decision["checks"]["budget"]["caps_absent"]) != bool(expect["caps_absent"]):
        problems.append("caps_absent is %r" % decision["checks"]["budget"]["caps_absent"])
    if reserved != expect["reserved_calls"]:
        problems.append("%d call(s) reserved; this case must reserve nothing" % reserved)
    if problems:
        for problem in problems:
            print("not ok - %s" % problem)
        return 1

    ev = result["evidence"]
    print("ok - case=%s kind=%s timing=%s (%s) policy=%s reserved=%d" % (
        result["case_id"], result["kind"], result["timing_decision"]["decision"],
        result["table_decision"]["zh"], result["policy_outcome"], reserved))
    print("ok - clause a: %s — needs %.4f USD to reach the %.0fs timeout, proposed %.2f (margin %.3fx)" % (
        ev["clause_a_timeout"]["verdict"], ev["clause_a_timeout"]["budget_needed_for_timeout_usd"],
        ev["clause_a_timeout"]["wall_timeout_s"], ev["clause_a_timeout"]["proposed_budget_usd"],
        ev["clause_a_timeout"]["margin_at_proposed_budget"]))
    print("ok - clause b: %s — band %.4f must fall below %.4f USD (%.1f%%)" % (
        ev["clause_b_noise_band"]["verdict"], ev["clause_b_noise_band"]["aa_band_usd"]["width"],
        ev["clause_b_noise_band"]["band_must_fall_below_usd"],
        ev["clause_b_noise_band"]["required_shrink_ratio"] * 100))
    print("ok - cost: quoted %s USD, same parameters cost %s USD, --only degraded probe %.2f USD" % (
        ev["cost"]["quoted_usd"],
        "-".join(str(v) for v in ev["cost"]["full_rerun_usd_by_runs_per_arm"].values()),
        ev["cost"]["only_degraded_probe_usd"]))
    print("ok - frozen round-1 report unchanged (sha256 %s)" % frozen_before[:16])
    print("rsi015-case-ok case=%s timing=pilot policy=%s reserved=%d" % (
        result["case_id"], result["policy_outcome"], reserved))
    return 0


if __name__ == "__main__":
    sys.exit(main())
