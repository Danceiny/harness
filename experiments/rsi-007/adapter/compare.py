#!/usr/bin/env python3
"""RSI-007 comparison: direct proposal vs Gear ACE on the same batch, model and budget.

Reads the three reports (shared baseline, direct proposal, Gear ACE — each written by
gear_ace_adapter.py / direct_proposal.py) and writes comparison.json + comparison.md:
search overhead, failure rate, human time, cost, tokens, wall time, the candidate diffs, and
a verdict with what was real and what was simulated.

  compare.py --baseline-report R --direct-report R --ace-report R --out DIR [--simulated]
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path


def _attempt_stats(attempts: list[dict]) -> dict:
    n = len(attempts)
    errored = sum(1 for a in attempts if a.get("exit") not in (0, None) or a.get("timed_out") or a.get("is_error"))
    timed_out = sum(1 for a in attempts if a.get("timed_out"))
    max_turns = sum(1 for a in attempts if a.get("subtype") == "error_max_turns")
    max_budget = sum(1 for a in attempts if a.get("subtype") == "error_max_budget_usd")
    cost_unknown = sum(1 for a in attempts if a.get("cost_usd") is None)
    tokens = {"input": 0, "cache_read": 0, "output": 0}
    for a in attempts:
        for key in tokens:
            tokens[key] += (a.get("tokens") or {}).get(key) or 0
    return {
        "attempts": n,
        "errored_or_timed_out": errored,
        "timed_out": timed_out,
        "error_max_turns": max_turns,
        "error_max_budget_usd": max_budget,
        "cost_unknown_attempts": cost_unknown,
        "tokens": tokens,
    }


def summarize(name: str, report: dict) -> dict:
    baseline = report["baseline"]
    outcome = report.get("outcome")
    if name == "direct-proposal":
        arm = report.get("direct")
    else:
        ace = report.get("ace") or {}
        nominee = ace.get("nominee")
        arm = (ace.get("evaluations") or {}).get(nominee)
        if arm is None:
            raise SystemExit(
                f"{name}: report has no candidate evaluation (fallback or failure: "
                f"{report.get('fallback_reason', '')})"
            )
    grades = arm["grades"]
    overhead = report.get("search_overhead") or {}
    failed = [g["task_id"] for g in grades if not g["passed"]]
    # What the arm spent beyond the shared baseline: meta/proposal calls + every candidate
    # evaluation it ran (for ACE that includes the rejected candidates; for direct the one
    # candidate). The shared baseline is reported once, separately.
    if name == "direct-proposal":
        extra_evals_cost = arm.get("cost_usd") or 0.0
        extra_evals = 1
        extra_attempts = len(arm.get("attempts") or [])
        extra_cost_unknown = arm.get("cost_unknown_attempts", 0)
        extra_tokens = arm.get("tokens") or {}
        search_attempts_list = arm.get("attempts") or []
    else:
        ace = report.get("ace") or {}
        extra_evals_cost = 0.0
        extra_evals = 0
        extra_attempts = 0
        extra_cost_unknown = 0
        extra_tokens = {"input": 0, "cache_read": 0, "output": 0}
        search_attempts_list = []
        for cid, ev in (ace.get("evaluations") or {}).items():
            if cid == "anchor":
                continue
            extra_evals += 1
            search_attempts_list.extend(ev.get("attempts") or [])
            extra_evals_cost += ev.get("cost_usd") or 0.0
            extra_attempts += len(ev.get("attempts") or [])
            extra_cost_unknown += ev.get("cost_unknown_attempts", 0)
            for key in extra_tokens:
                extra_tokens[key] += (ev.get("tokens") or {}).get(key) or 0
    meta_cost = overhead.get("meta_cost_usd") or 0.0
    total_arm_cost = round(extra_evals_cost + meta_cost, 4)
    attempt_stats = _attempt_stats(arm.get("attempts") or [])
    search_stats = _attempt_stats(search_attempts_list)
    return {
        "arm": name,
        "mode": report.get("mode"),
        "engine": report.get("engine"),
        "simulated": bool(report.get("simulated")),
        "outcome": outcome or (
            "improved" if arm["passed"] > baseline["passed"]
            else "regressed" if arm["passed"] < baseline["passed"] else "unchanged"
        ),
        "candidate_id": (report.get("manifest") or {}).get("id"),
        "candidate_passed": arm["passed"],
        "candidate_total": arm["total"],
        "candidate_pass_rate": round(arm["passed"] / arm["total"], 4) if arm["total"] else None,
        "candidate_failed_tasks": failed,
        "baseline_passed": baseline["passed"],
        "baseline_total": baseline["total"],
        "baseline_pass_rate": round(baseline["passed"] / baseline["total"], 4) if baseline["total"] else None,
        "delta_passed": arm["passed"] - baseline["passed"],
        "failure_rate": (round(1 - arm["passed"] / arm["total"], 4) if arm["total"] else None),
        "candidate_eval_cost_usd": arm.get("cost_usd"),
        "candidate_eval_tokens": arm.get("tokens"),
        "candidate_eval_wall_s": arm.get("wall_s"),
        "candidate_attempts": attempt_stats,
        "search_attempts": search_stats,
        "meta_calls": overhead.get("meta_calls"),
        "meta_cost_usd": meta_cost,
        "meta_wall_s": overhead.get("meta_wall_s"),
        "meta_turns": overhead.get("meta_turns"),
        "candidates_evaluated": extra_evals,
        "candidate_search_attempts": extra_attempts,
        "candidate_search_cost_usd": round(extra_evals_cost, 4),
        "candidate_search_tokens": extra_tokens,
        "candidate_search_cost_unknown_attempts": extra_cost_unknown,
        "candidates_proposed": overhead.get("candidates_proposed"),
        "search_overhead_usd": round(meta_cost + extra_evals_cost, 4),
        "total_model_cost_usd": total_arm_cost,
        "search_overhead_share": (
            round((meta_cost + extra_evals_cost) / total_arm_cost, 4) if total_arm_cost > 0 else None
        ),
        # Headless: every run used bypassPermissions with stdin closed, so no human answered
        # anything. permission_denials is the count of tool calls the CLI refused, reported
        # separately so a reviewer can see the loop never blocked on a human.
        "human_interventions": 0,
        "permission_denials": sum(int(a.get("permission_denials") or 0) for a in arm.get("attempts") or []),
        "rsi_check_ok": bool((report.get("rsi_check") or {}).get("ok")),
        "rsi_check_stdout": (report.get("rsi_check") or {}).get("stdout", ""),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline-report", required=True)
    parser.add_argument("--direct-report", required=True)
    parser.add_argument("--ace-report", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--simulated", action="store_true")
    args = parser.parse_args()
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    baseline = json.loads(Path(args.baseline_report).read_text(encoding="utf-8"))
    direct = json.loads(Path(args.direct_report).read_text(encoding="utf-8"))
    ace = json.loads(Path(args.ace_report).read_text(encoding="utf-8"))
    rows = [summarize("direct-proposal", direct), summarize("ace", ace)]
    base = baseline["baseline"]
    base_attempts = base.get("attempts") or []
    base_row = {
        "passed": base["passed"], "total": base["total"],
        "pass_rate": round(base["passed"] / base["total"], 4) if base["total"] else None,
        "cost_usd": base.get("cost_usd"), "tokens": base.get("tokens"), "wall_s": base.get("wall_s"),
        "cost_unknown_attempts": sum(1 for a in base_attempts if a.get("cost_usd") is None),
        "attempts": _attempt_stats(base_attempts),
        "grades": [{"task_id": g["task_id"], "passed": g["passed"], "evidence_id": g.get("evidence_id")} for g in base["grades"]],
    }
    sim = args.simulated or all(r["simulated"] for r in rows)
    comparison = {
        "schema": "harness.rsi007.comparison/v0",
        "simulated": bool(sim),
        "note": (
            "SIMULATED fixture run (toy checks over the playbook text; no model call, no task run): "
            "proves the adapter wiring only, not a measured improvement."
            if sim else
            "REAL run: headless claude -p task attempts on the three exploration replay seeds, graded "
            "by the hidden acceptance through harness prove. One baseline shared by both arms."
        ),
        "baseline": base_row,
        "arms": rows,
        "candidate_diff": {
            "direct-proposal": ((direct.get("manifest") or {}).get("experiment") or {}).get("delta"),
            "ace": (
                ""
                if (ace.get("outcome") == "no-improvement")
                else ((((ace.get("manifest") or {}).get("experiment") or {}).get("rounds") or [{}])[-1].get("diff") or "")
            ),
        },
        "ace_rounds": ((ace.get("manifest") or {}).get("experiment") or {}).get("rounds"),
        "ace_evidence_source": ((ace.get("manifest") or {}).get("experiment") or {}).get("evidence_source"),
        "direct_evidence_source": ((direct.get("manifest") or {}).get("experiment") or {}).get("evidence_source"),
    }
    (out / "comparison.json").write_text(json.dumps(comparison, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    lines = [
        f"# RSI-007 comparison — {'SIMULATED (fixture)' if sim else 'REAL'}",
        "",
        f"Baseline (shared): **{base_row['passed']}/{base_row['total']}** passed, "
        f"cost ${base_row['cost_usd']} ({base_row['cost_unknown_attempts']} timed-out attempt(s) cost unreported), "
        f"wall {base_row['wall_s']} s.",
        "",
        "| Arm | Outcome | Candidate | Passed | Failure rate | Meta calls (USD) | Candidate evaluations (USD) | Cost beyond shared baseline (USD) | Task attempts stopped by a cap | Human interventions | rsi check |",
        "|---|---|---|---|---|---|---|---|---|---|---|",
    ]
    for r in rows:
        att = r["search_attempts"]
        lines.append(
            f"| {r['arm']} | {r['outcome']} | {r['candidate_id']} | {r['candidate_passed']}/{r['candidate_total']} "
            f"(Δ {r['delta_passed']:+d}) | {r['failure_rate']} | "
            f"{r['meta_calls']} (${r['meta_cost_usd']}) | {r['candidates_evaluated']} (${r['candidate_search_cost_usd']}; "
            f"{att['attempts']} task attempts) | {r['total_model_cost_usd']} | "
            f"{att['timed_out']} timed out, {att['error_max_turns']} max-turns, {att['error_max_budget_usd']} max-budget | "
            f"{r['human_interventions']} | {'ok' if r['rsi_check_ok'] else 'FAILED'} |"
        )
    lines += ["", "## Candidate diffs", ""]
    for r in rows:
        lines.append(f"### {r['arm']} ({r['candidate_id']})")
        lines.append("")
        if r["outcome"] == "no-improvement":
            lines.append("Candidate diff: none — ACE nominated the anchor, so the shipped playbook is unchanged.")
            lines.append("")
            lines.append("Round proposals considered and rejected by ACE:")
            for rnd in comparison["ace_rounds"] or []:
                delta = rnd.get("delta") or {}
                lines.append(f"- round {rnd['round']} ({rnd['candidate']}): add={len(delta.get('add') or [])}, "
                             f"replace={len(delta.get('replace') or [])}, remove={len(delta.get('remove') or [])}")
            lines.append("")
            continue
        lines.append("```diff")
        if r["arm"] == "ace":
            rounds = comparison["ace_rounds"] or []
            lines.append(rounds[-1]["diff"] if rounds else "(no rounds)")
        else:
            lines.append(json.dumps(comparison["candidate_diff"]["direct-proposal"], indent=1, ensure_ascii=False))
        lines.append("```")
        lines.append("")
    (out / "comparison.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(json.dumps(comparison, indent=1, ensure_ascii=False)[:4000])
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
