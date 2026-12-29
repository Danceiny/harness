#!/usr/bin/env python3
"""RSI-015 (#90): put one real pending case through the timing policy as it stands.

Unlike `demo.py`, whose queue entries and timing cases are synthetic samples, a case under
`cases/` is a **real** pending decision. Nothing about a case is invented: its hypothesis is the one
the experiment recorded for itself, and every number in its evidence is recomputed here from that
experiment's frozen results, read-only.

  * `cases/rsi-005-three-rounds/` — the spend roadmap #14 asks to schedule: issue **#22**
    (RSI-005), the next run of the three-round loop, whose round 1 called no model at all.
  * `cases/rsi-002-round-2/` — issue **#20** (RSI-002), round 2 of the two-binary comparison.

What is real: the local `harness` binary (`evolve queue --timing`, `economics round`,
`economics reconcile`) in a scratch HARNESS_HOME, the policy selection, and the arithmetic over the
frozen results a case names. What is not run: the experiment itself. No model is called, no money
is spent, nothing is reserved, and every frozen file a case reads is checked to be unchanged.

Usage: python3 experiments/rsi-015/case.py [--case DIR] [--out DIR] [--binary PATH]
       python3 experiments/rsi-015/case.py --all   # every case under cases/, in protocol order
"""
from __future__ import annotations

import argparse
import copy
import hashlib
import json
import os
import subprocess
import sys
import tempfile
from datetime import datetime, timedelta, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
sys.path.insert(0, str(HERE))

import policy  # noqa: E402

CASE_SCHEMA = "harness.rsi015.case.result/v1"

# Ends what hangs, and says nothing else: how long a program takes is the machine's business.
HANG_SECONDS = 600


def load(path):
    """Read one JSON artefact. A plan template still holds the loop's placeholders.

    `experiments/rsi-005/compare/plan-template.json` is filled in by
    `experiments/rsi-005/loop.py` before it parses; only `__RUNS__` sits outside quotes, so that
    one placeholder is given the same shape the loop gives it (its real value comes from
    `rounds.json`, which this case reads separately).
    """
    text = Path(path).read_text(encoding="utf-8")
    if "__RUNS__" in text:
        text = text.replace("__RUNS__", "0")
    return json.loads(text)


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

    def at(self, now):
        """Move the fixed clock; every call is explicit about the instant it asks about."""
        self.env["HARNESS_NOW"] = now
        return self

    def json_call(self, *args):
        proc = subprocess.run([self.binary, *[str(a) for a in args]], env=self.env,
                              cwd=str(self.home.parent), capture_output=True, text=True,
                              timeout=HANG_SECONDS)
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


def rsi002_rerun_parameters(frozen, protocol):
    """#20: can RSI-002's next-round parameters produce the two outcomes they claim?

    Offline arithmetic over the frozen `experiments/rsi-002/results/report.json`: no model call,
    no money.
    """
    report = frozen["experiments/rsi-002/results/report.json"]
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


def rsi005_real_proposal_arm(frozen, protocol):
    """#22: what would the three-round loop's next run cost, and is any part affordable now?

    Round 1 of RSI-005 called no model: `scripts/fake_agent.sh` is a deterministic fake engineer
    and the candidate step's usage is fixture-declared, so its 116,800 tokens / 0.516 USD are
    simulated accounting over a real ledger. Its own first unresolved item asks the next round to
    make that real. This prices both halves of that from what the repository already measured: the
    product's built-in price table for the proposal call, and the only real headless-engineer runs
    anywhere in this checkout (RSI-002's six runs) for the comparison runner.
    """
    report = frozen["experiments/rsi-002/results/report.json"]
    rounds = frozen["experiments/rsi-005/rounds.json"]
    template = frozen["experiments/rsi-005/compare/plan-template.json"]

    three = [r for r in rounds["rounds"] if r["id"] in protocol["loop_rounds"]]
    usage = three[0]["candidate"]["proposal_usage"]
    runs_per_compare = three[0]["compare"]["runs"]
    arms = len(protocol["compare_arms"])
    compare_runs = len(three) * runs_per_compare * arms

    # Priced exactly as `economics reserve/settle` prices it: rust/src/economics/ledger.rs
    # DEFAULT_PRICING, version builtin-2026-12-20.
    prices = policy.BUILTIN_PRICES
    proposal = {}
    for model, price in sorted(prices.items()):
        micro = sum(int(usage.get(kind, 0)) * price[kind] // 1_000_000
                    for kind in ("input", "output", "cache_read", "cache_write"))
        proposal[model] = {"one_round_micro": micro,
                           "three_rounds_usd": round(len(three) * micro / 1_000_000, 4)}

    costs = [run["cost_usd"] for run in report["runs"]]
    walls = [run["wall_s"] for run in report["runs"]]
    measured = {
        "source": "experiments/rsi-002/results/report.json (the only real headless-engineer runs in this checkout)",
        "runs": len(costs),
        "cost_usd": {"min": round(min(costs), 4), "mean": round(sum(costs) / len(costs), 4),
                     "max": round(max(costs), 4)},
        "wall_s": {"min": round(min(walls), 1), "mean": round(sum(walls) / len(walls), 1),
                   "max": round(max(walls), 1)},
        "caveat": "measured on the 3-file calc-owners fixture; RSI-005's fixture is this repository "
                  "itself, so these are a floor, not an estimate for that task",
    }
    runner = template["runner"]
    cap_usd = float(runner["budget_usd"])
    cap_s = float(runner["timeout_s"])
    model = protocol["model"]
    cheap = proposal[model]["three_rounds_usd"]
    dear = {k: round(compare_runs * v, 2) for k, v in
            (("min", min(costs)), ("mean", sum(costs) / len(costs)), ("max", max(costs)))}

    return {
        "source": sorted(frozen),
        "method": "offline arithmetic over frozen round-1 artefacts and the product's own price "
                  "table; no model call, no money",
        "round_1_was_free": {
            "claim": "round 1 of the three-round loop called no model, so its economics are declared, not measured",
            "runner": "experiments/rsi-005/scripts/fake_agent.sh (deterministic; prints a fixed "
                      "stream-json envelope with 3,000 input + 300 output tokens)",
            "proposal_usage_is_fixture_declared": usage,
            "ledger_total_round_1": "116,800 tokens / 0.516 USD over six rounds, simulated usage "
                                    "settled through the real ledger; real model spend 0",
        },
        "cheap_half_real_proposal_call": {
            "claim": "making the proposal call real needs no change to the comparison plan",
            "priced_from": "rust/src/economics/ledger.rs DEFAULT_PRICING (builtin-2026-12-20), the "
                           "same table economics reserve/settle uses",
            "declared_usage": usage,
            "rounds": len(three),
            "by_model_usd": {m: v["three_rounds_usd"] for m, v in proposal.items()},
            "at_round_model_usd": cheap,
            "verdict": "affordable now",
        },
        "dear_half_real_engineer_runs": {
            "claim": "making the comparison runner real is the expensive half, and the plan blocks it first",
            "compare_runs": compare_runs,
            "arithmetic": "%d rounds x %d runs x %d arms" % (len(three), runs_per_compare, arms),
            "measured_real_engineer": measured,
            "three_rounds_usd": dear,
            "plan_caps_today": {"budget_usd": cap_usd, "timeout_s": cap_s,
                                "cli": runner["cli"], "model": runner["model"]},
            "budget_cap_binds_below_every_measured_run": cap_usd < min(costs),
            "cheapest_measured_run_over_cap": round(min(costs) / cap_usd, 1),
            "runs_the_timeout_would_cut_short": sum(1 for wall in walls if wall > cap_s),
            "verdict": "blocked before it is a question of money",
            "detail": (
                "the comparison plan still carries the fake engineer's caps (%.2f USD, %.0f s, cli %s): "
                "the budget cap is %.1fx below the cheapest real run ever measured here (%.4f USD) and "
                "the timeout would cut short %d of the %d measured runs. Swapping a real engineer in "
                "without raising both caps buys %d budget-killed runs and no comparison."
                % (cap_usd, cap_s, runner["cli"], min(costs) / cap_usd, min(costs),
                   sum(1 for wall in walls if wall > cap_s), len(walls), compare_runs)
            ),
        },
        "split": {
            "proposal_share_of_mean_total": round(cheap / (cheap + dear["mean"]), 4),
            "detail": (
                "the half RSI-005's own next hypothesis names (the proposal call) is %.4f USD for "
                "%d rounds at %s, %.1f%% of the %.2f USD mean total; the half it does not name (a real "
                "engineer in the comparison) is %.2f-%.2f USD and needs a plan change first. They can "
                "be bought separately, and nothing says they must be bought together."
                % (cheap, len(three), model, cheap / (cheap + dear["mean"]) * 100,
                   cheap + dear["mean"], dear["min"], dear["max"])
            ),
        },
    }


def latest_start_of(commitment):
    """Issue #14's rule, computed rather than asserted.

    > 从承诺交付日倒扣实施、独立复验和回退所需时间，得到最晚开工点。

    The delivery date minus implementation, independent re-verification and rollback. Each duration
    carries its own `basis` (`measured` or `assumed`) and the source it came from, so a reader can
    see which part of the subtraction is evidence and which is a stand-in.
    """
    parts = ("implementation_minutes", "reverify_minutes", "rollback_minutes")
    total = sum(float(commitment[name]["value"]) for name in parts)
    delivery = datetime.fromisoformat(commitment["delivery_at"].replace("Z", "+00:00"))
    latest = delivery - timedelta(minutes=total)
    return {
        "delivery_at": commitment["delivery_at"],
        "delivery_stated_as": commitment["delivery_stated_as"],
        "delivery_provenance": commitment["delivery_provenance"],
        "subtracted_minutes": {name: {"value": round(float(commitment[name]["value"]), 3),
                                      "basis": commitment[name]["basis"],
                                      "source": commitment[name]["source"]} for name in parts},
        "total_minutes": round(total, 3),
        "measured_minutes": round(sum(float(commitment[name]["value"]) for name in parts
                                      if commitment[name]["basis"] == "measured"), 3),
        "assumed_minutes": round(sum(float(commitment[name]["value"]) for name in parts
                                     if commitment[name]["basis"] == "assumed"), 3),
        "latest_start_at": latest.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    }


def commitment_view(commitment, now, timing_case):
    """The latest start, whether it has passed at `now`, and the stricter reading of the day."""
    view = latest_start_of(commitment)
    at = datetime.fromisoformat(view["latest_start_at"].replace("Z", "+00:00"))
    moment = datetime.fromisoformat(now.replace("Z", "+00:00"))
    view["now"] = now
    view["passed_at_now"] = moment >= at
    view["slack_minutes_at_now"] = round((at - moment).total_seconds() / 60, 1)
    # The owner said "today", not a time of day: the stricter reading is reported beside it so the
    # end-of-day choice is visible rather than buried.
    strict_delivery = view["delivery_at"].replace("23:59:59", "17:00:00")
    strict = latest_start_of(dict(commitment, delivery_at=strict_delivery))
    strict_at = datetime.fromisoformat(strict["latest_start_at"].replace("Z", "+00:00"))
    view["business_hours_reading"] = {
        "delivery_at": strict_delivery,
        "latest_start_at": strict["latest_start_at"],
        "passed_at_now": moment >= strict_at,
        "slack_minutes_at_now": round((strict_at - moment).total_seconds() / 60, 1),
    }
    # The timing case must carry exactly the latest start this subtraction produces.
    view["timing_case_latest_start"] = timing_case.get("latest_start")
    view["timing_case_agrees"] = timing_case.get("latest_start") == view["latest_start_at"]
    return view


EVIDENCE = {
    "rsi002-rerun-parameters": rsi002_rerun_parameters,
    "rsi005-real-proposal-arm": rsi005_real_proposal_arm,
}


def main(argv=None):
    parser = argparse.ArgumentParser(description="RSI-015: a real pending case through the policy")
    parser.add_argument("--case", default="")
    parser.add_argument("--all", action="store_true", help="every case under cases/")
    parser.add_argument("--out", default="")
    parser.add_argument("--binary", default=os.environ.get("HARNESS_BIN") or str(REPO / "target" / "debug" / "harness"))
    args = parser.parse_args(argv)

    binary = Path(args.binary)
    if not binary.is_file():
        print("harness binary not found at %s; build it with cargo build --locked --bin harness" % binary,
              file=sys.stderr)
        return 1
    if args.all:
        failed = 0
        for directory in sorted(d for d in (HERE / "cases").iterdir() if (d / "protocol.json").is_file()):
            out = Path(args.out) / directory.name if args.out else ""
            failed += one_case(directory, out, binary)
        return 1 if failed else 0
    case_dir = Path(args.case) if args.case else HERE / "cases" / "rsi-002-round-2"
    return one_case(case_dir, Path(args.out) if args.out else "", binary)


def one_case(case_dir, out, binary):
    out = Path(out) if out else HERE / "results" / "cases" / case_dir.name
    protocol = load(case_dir / "protocol.json")
    mapping = load(case_dir / "mapping.json")
    timing = load(case_dir / "timing.json")
    now = protocol["now"]
    econ_round = protocol["economics_round"]
    model = protocol["model"]

    # Every frozen artefact this case reads, with its digest before and after: a case never
    # rewrites a frozen result.
    before = {path: digest(REPO / path) for path in protocol["frozen"]}
    frozen = {path: load(REPO / path) for path in protocol["frozen"]}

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
        commitment = commitment_view(protocol["commitment"], now, timing["cases"][0])
        if not commitment["timing_case_agrees"]:
            raise SystemExit(
                "the timing case's latest_start is %r but issue #14's subtraction gives %r"
                % (commitment["timing_case_latest_start"], commitment["latest_start_at"]))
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
            {"parent": protocol["parent"], "match": True,
             "parent_next_hypothesis": mapping["candidates"][0]["plan"]["hypothesis"]},
            {}, policy.empty_deferral_state(), [], now, model=model,
            timing_cases=policy.explicit_case_ids(timing),
        )

        # A delivery date makes the latest start computable, but it does not by itself reach 等:
        # `wait` needs Balance::Wait (savings above delay plus review), and the saving from waiting
        # is still unknown. Measured against the real binary on this case's own timing file with the
        # pilot removed and a full wait plan added — the most favourable shape 等 could have.
        probe_case = copy.deepcopy(timing["cases"][0])
        probe_case.pop("pilot", None)
        probe_case["wait"] = {
            "owner": protocol["owner"],
            "trigger": "an upstream change that would make this measurement cheaper",
            "review_at": protocol["wait_probe_review_at"],
            "fallback": "start on the current plan",
        }
        probe_path = scratch / "timing-wait-probe.json"
        write_json(probe_path, {"as_of": now, "cases": [probe_case]})
        code, probe_doc, err = kern.json_call("evolve", "queue", "--timing", str(probe_path), "--json")
        if code != 0 or not isinstance(probe_doc, dict):
            raise SystemExit("evolve queue --timing (wait probe) failed: %s" % err.strip())
        probe_row = ((probe_doc.get("timing") or {}).get("decisions") or [{}])[0]
        wait_probe = {
            "note": "the same case with the pilot removed and an owner, trigger, review time and "
                    "fallback added: the most favourable shape 等 could take here",
            "decision": probe_row.get("decision"),
            "reason": probe_row.get("reason"),
            "finding": "a delivery date does not reach 等. rust/src/evolve/timing.rs reaches the "
                       "`wait` branch only on Balance::Wait, and balance() returns Uncertain when "
                       "any of save, delay or review is unknown. The owner gave a delivery date, "
                       "which prices delay; what waiting would save is still unknown, so the "
                       "balance stays Uncertain and the decision falls to owner_review.",
        }

        # The deadline dates the decision: at the latest start the same case stops being `pilot`.
        # Measured by asking the real binary the same case again at that instant, not asserted.
        at_latest = commitment["latest_start_at"]
        write_json(scratch / "timing-at-latest.json", {"as_of": at_latest, "cases": [timing["cases"][0]]})
        code, latest_doc, err = kern.at(at_latest).json_call(
            "evolve", "queue", "--timing", str(scratch / "timing-at-latest.json"), "--json")
        kern.at(now)
        if code != 0 or not isinstance(latest_doc, dict):
            raise SystemExit("evolve queue --timing (latest-start probe) failed: %s" % err.strip())
        latest_row = ((latest_doc.get("timing") or {}).get("decisions") or [{}])[0]
        at_latest_probe = {
            "note": "the same case, unchanged, asked at its own latest start",
            "as_of": at_latest,
            "decision": latest_row.get("decision"),
            "reason": latest_row.get("reason"),
            "next": latest_row.get("next"),
            "finding": "the delivery date does not change today's decision, it dates it: the same "
                       "case reads `pilot` now and `now` (现在做) from %s, where the product's rule "
                       "fires on `latest start reached` and hands the fallback to the owner, who "
                       "holds the money." % at_latest,
        }

        # What the policy could not decide, measured rather than asserted: a second, capped round
        # of the same shape isolates the gates the authorization check returns before.
        probe_round = econ_round + "-capped-probe"
        code, _, err = kern.json_call("economics", "round", "--id", probe_round,
                                      "--tokens", "40000000", "--cost", "40", "--json")
        if code != 0:
            raise SystemExit("economics round (capped probe) failed: %s" % err.strip())
        capped = reconcile_snapshot(kern, probe_round)
        reserve_tokens = mapping["candidates"][0]["plan"]["reserve_tokens"]
        case_id = mapping["candidates"][0]["timing_case_id"]
        pilot = decisions[case_id].get("pilot")
        ok_uncapped, why_uncapped, detail_uncapped = policy.budget_check(reconcile, model, reserve_tokens, pilot=pilot)
        ok_capped, why_capped, detail_capped = policy.budget_check(capped, model, reserve_tokens, pilot=pilot)
        limits = {
            "note": "policy.budget_check called directly on real ledger output, to show what the "
                    "authorization gate returns before the policy ever reaches",
            "pilot_as_the_binary_reports_it": pilot,
            "against_the_real_uncapped_round": {"ok": ok_uncapped, "reason": why_uncapped, "detail": detail_uncapped},
            "against_a_capped_round_of_the_same_shape": {"ok": ok_capped, "reason": why_capped, "detail": detail_capped},
            "finding": "the zero-cost offline pilot this case needs is now a registered shape "
                       "(issue #365, closed 2026-12-25): both pilot caps at 0 mean the check spends "
                       "nothing, so budget_check allows it as zero_spend_pilot, nothing is reserved "
                       "and no step of the plan runs under it. Of the two requirements this case "
                       "reported, only pilot.max_tokens >= 1 ever fired here: plan.reserve_tokens "
                       "is what the round costs once the check answers (%d tokens), it is still "
                       "required to be positive, and it was never the gate that refused this "
                       "pilot. The remaining uncertainty is the owner's authorization, which is "
                       "missing evidence, not a gap in the policy." % reserve_tokens,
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
                k: decisions[case_id].get(k)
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
            "commitment": commitment,
            "wait_probe": wait_probe,
            "at_latest_start_probe": at_latest_probe,
            "policy_limits": limits,
            "evidence": EVIDENCE[protocol["evidence_kind"]](frozen, protocol),
        }
        write_json(out / "decision.json", result)
    finally:
        import shutil
        shutil.rmtree(scratch, ignore_errors=True)

    changed = [path for path, was in before.items() if digest(REPO / path) != was]
    if changed:
        print("not ok - a frozen artefact changed: %s" % ", ".join(changed), file=sys.stderr)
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
    if bool(result["commitment"]["passed_at_now"]) != bool(expect["latest_start_passed"]):
        problems.append("latest start %s at %s, expected passed=%r" % (
            result["commitment"]["latest_start_at"], now, expect["latest_start_passed"]))
    if result["wait_probe"]["decision"] != "owner_review":
        problems.append("the wait probe decided %r, not owner_review" % result["wait_probe"]["decision"])
    if result["at_latest_start_probe"]["decision"] != "now":
        problems.append("at the latest start the case decided %r, not now"
                        % result["at_latest_start_probe"]["decision"])
    if problems:
        for problem in problems:
            print("not ok - %s" % problem)
        return 1

    print("ok - case=%s kind=%s issue=%s timing=%s (%s) policy=%s reserved=%d" % (
        result["case_id"], result["kind"], protocol["issue_short"],
        result["timing_decision"]["decision"], result["table_decision"]["zh"],
        result["policy_outcome"], reserved))
    for line in headlines(result["evidence"], protocol):
        print("ok - %s" % line)
    commitment = result["commitment"]
    print("ok - latest start %s (delivery %s - %.1f min: %.1f measured + %.1f assumed) — %s at %s, slack %.0f min" % (
        commitment["latest_start_at"], commitment["delivery_at"], commitment["total_minutes"],
        commitment["measured_minutes"], commitment["assumed_minutes"],
        "passed" if commitment["passed_at_now"] else "not passed", commitment["now"],
        commitment["slack_minutes_at_now"]))
    print("ok - a delivery date does not reach 等: with the pilot removed and a full wait plan the "
          "real binary says %s (%s)" % (result["wait_probe"]["decision"], result["wait_probe"]["reason"]))
    print("ok - at %s the same case reads %s (%s): the deadline dates the decision, it does not change today's" % (
        result["at_latest_start_probe"]["as_of"], result["at_latest_start_probe"]["decision"],
        result["at_latest_start_probe"]["reason"]))
    print("ok - %d frozen artefact(s) unchanged: %s" % (
        len(before), ", ".join("%s %s" % (path, was[:12]) for path, was in sorted(before.items()))))
    print("rsi015-case-ok case=%s timing=%s policy=%s reserved=%d" % (
        result["case_id"], result["timing_decision"]["decision"], result["policy_outcome"], reserved))
    return 0


def headlines(ev, protocol):
    """The one-line findings a reader (and the replay) can assert, per case."""
    if protocol["evidence_kind"] == "rsi002-rerun-parameters":
        return [
            "clause a: %s — needs %.4f USD to reach the %.0fs timeout, proposed %.2f (margin %.3fx)" % (
                ev["clause_a_timeout"]["verdict"], ev["clause_a_timeout"]["budget_needed_for_timeout_usd"],
                ev["clause_a_timeout"]["wall_timeout_s"], ev["clause_a_timeout"]["proposed_budget_usd"],
                ev["clause_a_timeout"]["margin_at_proposed_budget"]),
            "clause b: %s — band %.4f must fall below %.4f USD (%.1f%%)" % (
                ev["clause_b_noise_band"]["verdict"], ev["clause_b_noise_band"]["aa_band_usd"]["width"],
                ev["clause_b_noise_band"]["band_must_fall_below_usd"],
                ev["clause_b_noise_band"]["required_shrink_ratio"] * 100),
            "cost: quoted %s USD, same parameters cost %s USD, --only degraded probe %.2f USD" % (
                ev["cost"]["quoted_usd"],
                "-".join(str(v) for v in ev["cost"]["full_rerun_usd_by_runs_per_arm"].values()),
                ev["cost"]["only_degraded_probe_usd"]),
        ]
    return [
        "round 1 called no model: %s" % ev["round_1_was_free"]["ledger_total_round_1"],
        "cheap half (real proposal call): %.4f USD for 3 rounds at %s — %s, no plan change" % (
            ev["cheap_half_real_proposal_call"]["at_round_model_usd"], protocol["model"],
            ev["cheap_half_real_proposal_call"]["verdict"]),
        "dear half (%d real engineer runs): %.2f-%.2f USD — %s" % (
            ev["dear_half_real_engineer_runs"]["compare_runs"],
            ev["dear_half_real_engineer_runs"]["three_rounds_usd"]["min"],
            ev["dear_half_real_engineer_runs"]["three_rounds_usd"]["max"],
            ev["dear_half_real_engineer_runs"]["verdict"]),
        "plan caps today %.2f USD / %.0fs: %.1fx below the cheapest real run and would cut short %d of %d" % (
            ev["dear_half_real_engineer_runs"]["plan_caps_today"]["budget_usd"],
            ev["dear_half_real_engineer_runs"]["plan_caps_today"]["timeout_s"],
            ev["dear_half_real_engineer_runs"]["cheapest_measured_run_over_cap"],
            ev["dear_half_real_engineer_runs"]["runs_the_timeout_would_cut_short"],
            ev["dear_half_real_engineer_runs"]["measured_real_engineer"]["runs"]),
    ]


if __name__ == "__main__":
    sys.exit(main())
