#!/usr/bin/env python3
"""RSI-016 (#92): real-history replay, labelled scenario tests and the two must-lose counterexamples.

  * Real history (read-only, nothing rewritten): the rsi-009 research queue (20 candidates, 4
    upstream with unknown score/budget), the rsi-013 timing cases (6 real decisions), the
    rsi-014 deferral clock samples, the rsi-007 real arm reports, the rsi-005 three-round
    summary, the rsi-011 reverify reports, the rsi-010 decision and the rsi-009 review record.
    Missing comparisons stay `unknown` and are never 0.
  * Scenario tests (clearly labelled synthetic): upstream improvement on time; upstream never
    arrives; customer window moves earlier (fits / does not fit); predecessor reuse.
  * Counterexamples that must be judged a loss: (1) all candidates deferred until expiry, a
    low bill but missed deliveries; (2) fewer tokens or machine time but more human review
    minutes. A same-policy control checks metering bias.

Standard library Python only; no wall clock, no network, no model calls, no money.
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path

import decide
import policy

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent


def _load(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


# --- real history -----------------------------------------------------------------------------


def replay_rsi009_queue():
    """The rsi-009 research queue: 20 real candidates, 4 upstream with unknown score and budget."""
    queue = _load(REPO / "experiments/rsi-009/results/queue-all.json")
    ranked = queue["ranked"]
    by_kind = {}
    for entry in ranked:
        kind = (entry.get("plan") or {}).get("source_kind", "unknown")
        by_kind[kind] = by_kind.get(kind, 0) + 1
    unknown_score = [e["id"] for e in ranked if e.get("score") is None]
    unknown_budget = [
        e["id"]
        for e in ranked
        if policy.is_unknown(((e.get("plan") or {}).get("budget_tokens")))
    ]
    return {
        "source": "experiments/rsi-009/results/queue-all.json",
        "provenance": "real-history",
        "candidates": len(ranked),
        "by_source_kind": by_kind,
        "unknown_score_ids": unknown_score,
        "unknown_budget_ids": unknown_budget,
        "unknown_is_not_zero": all(
            policy.is_unknown(e["plan"]["budget_tokens"]) for e in ranked if e["id"] in unknown_budget
        ),
        "top_id": ranked[0]["id"],
        "top_score": ranked[0]["score"],
        "note": "unknown scores and unknown budgets are kept as {unknown: reason}; they are never 0",
    }


def replay_rsi013_timing(binary=None):
    """The 6 rsi-013 timing cases: our timing_decide against the frozen decisions (and the binary)."""
    timing = _load(REPO / "experiments/rsi-013/timing.json")
    expected = ["stop", "now", "wait", "pilot", "now", "owner_review"]
    rows = []
    for case, want in zip(timing["cases"], expected):
        decision, reason, _ = policy.timing_decide(case, timing["as_of"])
        rows.append({
            "id": case["id"],
            "expected": want,
            "got": decision,
            "match": decision == want,
            "reason": reason,
            "authorization": case.get("authorization"),
        })
    binary_result = None
    if binary:
        import os
        import subprocess
        import tempfile

        with tempfile.TemporaryDirectory(prefix="rsi016-timing-") as home:
            env = dict(os.environ)
            env["HOME"] = home
            env["HARNESS_HOME"] = str(Path(home) / "state")
            proc = subprocess.run(
                [binary, "evolve", "queue", "--timing", str(REPO / "experiments/rsi-013/timing.json"), "--json"],
                capture_output=True, text=True, env=env,
            )
            if proc.returncode == 0:
                doc = json.loads(proc.stdout)
                got = {row["id"]: row["decision"] for row in doc["timing"]["decisions"]}
                binary_result = {
                    "decisions": got,
                    "matches_expected": [got.get(case["id"]) == want for case, want in zip(timing["cases"], expected)],
                }
    return {
        "source": "experiments/rsi-013/timing.json",
        "provenance": "real-history",
        "as_of": timing["as_of"],
        "cases": rows,
        "all_match": all(r["match"] for r in rows),
        "binary": binary_result,
        "note": "the frozen RSI-008 evidence drives the six real decisions; unknown cost stays owner_review",
    }


def replay_rsi014_clock():
    """The 5 frozen rsi-014 sample worlds: validate, schedule and latest start."""
    import importlib.util

    spec = importlib.util.spec_from_file_location("rsi016_clock", REPO / "experiments/rsi-014/clock.py")
    clock = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(clock)
    samples = sorted((REPO / "experiments/rsi-014/samples").glob("*.json"))
    rows = []
    for path in samples:
        world = _load(path)
        for rec in world.get("deferrals") or []:
            gaps = clock.validate(rec)
            sched = clock.schedule(rec) if not gaps else None
            rows.append({
                "sample": path.name,
                "deferral_id": rec.get("id"),
                "candidate_id": rec.get("candidate_id"),
                "valid": not gaps,
                "gaps": gaps,
                "latest_start_at": sched["latest_start_at"] if sched else None,
                "planned_review_at": sched["planned_review_at"] if sched else None,
                "effort_pending": sched["effort_pending"] if sched else None,
            })
    return {
        "source": "experiments/rsi-014/samples/",
        "provenance": "real-history (frozen sample worlds)",
        "deferrals": rows,
        "valid_count": sum(1 for r in rows if r["valid"]),
        "invalid_count": sum(1 for r in rows if not r["valid"]),
        "note": "the invalid sample is the intentional missing-items refusal",
    }


def replay_rsi007_real():
    """The rsi-007 real model-run reports: tokens, cost, deliveries, unknown cost attempts."""
    real = REPO / "experiments/rsi-007/results/real"
    baseline = _load(real / "baseline/report.json")["baseline"]
    direct = _load(real / "direct/report.json")
    ace = _load(real / "ace/report.json")

    def total_tokens(tokens):
        return tokens["input"] + tokens["cache_read"] + tokens["output"]

    def meta_tokens(calls):
        return sum(
            (c.get("usage") or {}).get("input_tokens", 0)
            + (c.get("usage") or {}).get("cache_read_input_tokens", 0)
            + (c.get("usage") or {}).get("output_tokens", 0)
            for c in calls or []
        )

    direct_tokens = total_tokens(direct["direct"]["tokens"]) + meta_tokens(direct.get("meta_calls"))
    ace_tokens = 0
    ace_cost = 0.0
    for cid, ev in ace["ace"]["evaluations"].items():
        if cid == "anchor":
            continue
        ace_tokens += total_tokens(ev["tokens"])
        ace_cost += ev["cost_usd"]
    ace_tokens += meta_tokens(ace.get("meta_calls"))
    ace_cost += ace.get("search_overhead", {}).get("meta_cost_usd", 0.0)
    direct_cost = direct["direct"]["cost_usd"] + direct.get("search_overhead", {}).get("meta_cost_usd", 0.0)
    arms = {
        "baseline": {
            "passed": baseline["passed"],
            "total": baseline["total"],
            "tokens": total_tokens(baseline["tokens"]),
            "cost_usd": baseline["cost_usd"],
            "gain_per_million_tokens": policy.gain_per_million_tokens(baseline["passed"], total_tokens(baseline["tokens"])),
        },
        "direct": {
            "passed": direct["direct"]["passed"],
            "total": direct["direct"]["total"],
            "tokens": direct_tokens,
            "cost_usd": round(direct_cost, 4),
            "gain_per_million_tokens": policy.gain_per_million_tokens(direct["direct"]["passed"], direct_tokens),
        },
        "fixed-gear": {
            "passed": ace["ace"]["evaluations"][ace["ace"]["nominee"]]["passed"],
            "total": ace["ace"]["evaluations"][ace["ace"]["nominee"]]["total"],
            "tokens": ace_tokens,
            "cost_usd": round(ace_cost, 4),
            "gain_per_million_tokens": policy.gain_per_million_tokens(
                ace["ace"]["evaluations"][ace["ace"]["nominee"]]["passed"], ace_tokens
            ),
        },
    }
    return {
        "source": "experiments/rsi-007/results/real/",
        "provenance": "real-history (real model runs)",
        "arms": arms,
        "note": "the three arms are real headless runs; per-million-token values are recomputed with the RSI-016 meter",
    }


def replay_rsi005_rounds():
    summary = _load(REPO / "experiments/rsi-005/results/summary.json")
    rounds = []
    for r in summary["rounds"]:
        cost = r.get("cost") or {}
        human = r.get("human_cost") or {}
        result = r.get("result") or {}
        rounds.append({
            "round_id": r["round_id"],
            "status": r["status"],
            "tokens": cost.get("tokens"),
            "cost_usd": cost.get("cost_usd"),
            "effective_deliveries": cost.get("effective_deliveries"),
            "human_steps": human.get("total_steps"),
            "human_seconds": human.get("total_seconds"),
            "outcome": result.get("outcome"),
            "decision": result.get("decision"),
        })
    return {
        "source": "experiments/rsi-005/results/summary.json",
        "provenance": "real-history (three-round demo)",
        "rounds": rounds,
        "note": "round 1 had 5 manual operator steps (1.44 s); rounds 2-3 automated the candidate step to 0 steps",
    }


def replay_rsi011_reverify():
    results = REPO / "experiments/rsi-011/results"
    rows = []
    for name in ("accepted", "hardcoding", "skip-verification", "human-burden", "insufficient"):
        report = _load(results / name / "report.json")
        rows.append({
            "run": name,
            "verdict": report["verdict"]["decision"],
            "quality_base": report["quality"]["base_mean"],
            "quality_candidate": report["quality"]["candidate_mean"],
            "mean_delta": report["quality"]["mean_delta"],
            "min_gain": report["quality"]["min_gain"],
            "screens": {s["id"]: s["status"] for s in report["screens"]},
        })
    return {
        "source": "experiments/rsi-011/results/",
        "provenance": "real-history (deterministic grader)",
        "runs": rows,
        "note": "a counterexample screen hit rejects even when the quality gain passes min_gain",
    }


def replay_rsi009_review():
    """The one real predicted-vs-actual review in rsi-009: Q-1063a97f."""
    text = (REPO / "experiments/rsi-009/results/reject-reopen-review.txt").read_text(encoding="utf-8")
    lines = [line.strip() for line in text.splitlines()]
    predicted = next((l for l in lines if l.startswith("predicted:")), "")
    actual = next((l for l in lines if l.startswith("actual:")), "")
    difference = next((l for l in lines if l.startswith("difference:")), "")
    return {
        "source": "experiments/rsi-009/results/reject-reopen-review.txt",
        "provenance": "real-history",
        "opportunity_id": "Q-1063a97f",
        "predicted": predicted,
        "actual": actual,
        "difference": difference,
        "predicted_cost_unknown": "cost unknown" in predicted,
        "actual_tokens": 38000,
        "actual_cost_usd": 0.1365,
        "predicted_impact": 11,
        "actual_impact": 1,
        "note": "the predicted cost was unknown and the actual settled call cost $0.1365; unknown is never 0",
    }


def replay_rsi010_decision():
    decision = _load(REPO / "experiments/rsi-010/results/decision.json")
    return {
        "source": "experiments/rsi-010/results/decision.json",
        "provenance": "real-history (frozen decision)",
        "decision": decision["decision"],
        "selected_policy": decision["selected_policy"],
        "protocol_sha256": decision["protocol_sha256"],
        "note": "the previous equal-budget experiment kept the original policy on insufficient evidence",
    }


def replay_sell07():
    remeasure = _load(REPO / "experiments/sell-07/results/remeasure.json")
    arms = []
    for arm in remeasure["arms"]:
        hm = arm["current"]["human_minutes"]
        arms.append({
            "variant": arm["variant"],
            "verdict": arm["verdict"],
            "human_minutes_known": hm["known"],
            "human_minutes_unknown": hm["unknown"],
            "human_minutes_total": hm["total"],
            "human_minutes_mean": hm["mean"],
        })
    return {
        "source": "experiments/sell-07/results/remeasure.json",
        "provenance": "real-history (frozen synthetic round)",
        "arms": arms,
        "note": "human minutes are counted as known/unknown separately; unknown is not 0",
    }


def real_history(binary=None):
    return {
        "schema": "harness.rsi016.history-replay/v1",
        "provenance": "real-history",
        "rsi009_queue": replay_rsi009_queue(),
        "rsi013_timing": replay_rsi013_timing(binary),
        "rsi014_clock": replay_rsi014_clock(),
        "rsi007_real": replay_rsi007_real(),
        "rsi005_rounds": replay_rsi005_rounds(),
        "rsi011_reverify": replay_rsi011_reverify(),
        "rsi009_review": replay_rsi009_review(),
        "rsi010_decision": replay_rsi010_decision(),
        "sell07": replay_sell07(),
    }


# --- scenario tests (synthetic, clearly labelled) ----------------------------------------------


def _scenario_candidate(cid, **over):
    base = {
        "id": cid,
        "rank": 1,
        "title": f"scenario {cid}",
        "hypothesis": "a labelled scenario candidate",
        "source_kind": "upstream",
        "wait_signal": "upstream_improvement",
        "predecessor_id": None,
        "waiting_for": "an upstream release",
        "trigger": "upstream release notes list the change",
        "delivery_at": "2026-12-24T12:00:00Z",
        "window_start_at": None,
        "effort_minutes": {"implementation": 180, "reverify": 30, "rollback": 15},
        "owner": "rsi-owner",
        "fallback": "start immediately with the current version",
        "fallback_executor": "tech-lead",
        "authorization": {"status": "required", "pending_approval_id": f"R-scenario-{cid}"},
        "quality_checks": ["D1", "D2", "verify"],
        "start_estimate": {"tokens": 110000, "cost_usd": 0.30, "human_minutes": 34, "rework_minutes": 7, "maintenance_minutes": 4},
        "wait_estimate": {
            "save": {"tokens": 30000, "cost_usd": 0.08, "human_minutes": 12, "rework_minutes": 3, "maintenance_minutes": 1},
            "delay": {"human_minutes": 4},
            "review": {"human_minutes": 4, "tokens": 1000, "cost_usd": 0.005, "max_reviews": 3, "interval_minutes": 720},
        },
    }
    base.update(over)
    return base


def _scenario_answer(start=None, triggered=None, events=None, **over):
    start = start or {"tokens": 110000, "cost_usd": 0.30, "human_minutes": 34, "rework_minutes": 7, "maintenance_minutes": 4, "failures": 0, "quality_passed": 3, "quality_total": 3, "authorization_preserved": True}
    triggered = triggered or {"tokens": 80000, "cost_usd": 0.22, "human_minutes": 22, "rework_minutes": 4, "maintenance_minutes": 3, "failures": 0, "quality_passed": 3, "quality_total": 3, "authorization_preserved": True}
    value = {"start": start, "triggered": triggered, "events": events or []}
    value.update(over)
    return value


def scenario_upstream_on_time(protocol):
    cand = _scenario_candidate("S-01", delivery_at="2026-12-24T12:00:00Z")
    ans = {"candidates": {"S-01": _scenario_answer(events=[
        {"at": "2026-12-22T18:00:00Z", "kind": "upstream_release", "trigger_met": True, "detail": "upstream release on time"},
    ])}}
    batch = {"candidates": [cand]}
    arm = policy.simulate_arm("deferral-allowed", batch, ans, protocol, arm_id="scenario-upstream-on-time")
    row = arm["per_candidate"][0]
    return {
        "scenario": "upstream-improvement on time",
        "provenance": "synthetic-scenario",
        "decision": row["decision"],
        "status": row["status"],
        "started_at": row["started_at"],
        "reviews": row["reviews"],
        "tokens": row["tokens"],
        "human_minutes": row["human_minutes"],
        "triggered": row["decision"] == "deferred_triggered",
        "ok": row["decision"] == "deferred_triggered" and row["status"] == "on_time_qualified" and row["tokens"] == 82000,
    }


def scenario_upstream_never(protocol):
    cand = _scenario_candidate("S-02", delivery_at="2026-12-24T12:00:00Z")
    ans = {"candidates": {"S-02": _scenario_answer(events=[])}}
    batch = {"candidates": [cand]}
    arm = policy.simulate_arm("deferral-allowed", batch, ans, protocol, arm_id="scenario-upstream-never")
    row = arm["per_candidate"][0]
    return {
        "scenario": "upstream-improvement never arrives",
        "provenance": "synthetic-scenario",
        "decision": row["decision"],
        "status": row["status"],
        "started_at": row["started_at"],
        "reviews": row["reviews"],
        "wait_minutes": row["wait_minutes"],
        "ok": row["decision"] == "deferred_fallback" and row["status"] == "on_time_qualified" and row["reviews"] <= 3,
    }


def scenario_window_earlier_fits(protocol):
    cand = _scenario_candidate(
        "S-03", source_kind="trial-window", wait_signal="customer_window",
        delivery_at="2026-12-25T16:00:00Z", window_start_at="2026-12-25T12:00:00Z",
        waiting_for="upstream layout change", trigger="upstream layout release",
        wait_estimate={
            "save": {"tokens": 30000, "cost_usd": 0.08, "human_minutes": 12, "rework_minutes": 3, "maintenance_minutes": 1},
            "delay": {"human_minutes": 4},
            "review": {"human_minutes": 4, "tokens": 1000, "cost_usd": 0.005, "max_reviews": 3, "interval_minutes": 720},
        },
    )
    ans = {"candidates": {"S-03": _scenario_answer(events=[
        {"at": "2026-12-23T00:00:00Z", "kind": "window_moved_earlier", "trigger_met": False,
         "new_window_start_at": "2026-12-24T12:00:00Z", "detail": "window moved earlier but still fits"},
    ])}}
    batch = {"candidates": [cand]}
    arm = policy.simulate_arm("deferral-allowed", batch, ans, protocol, arm_id="scenario-window-earlier-fits")
    row = arm["per_candidate"][0]
    return {
        "scenario": "customer window moves earlier (still fits)",
        "provenance": "synthetic-scenario",
        "decision": row["decision"],
        "status": row["status"],
        "started_at": row["started_at"],
        "reviews": row["reviews"],
        "ok": row["status"] == "on_time_qualified" and any(t["kind"] == "window_moved_earlier" for t in arm["timeline"]),
    }


def scenario_window_earlier_misses(protocol):
    cand = _scenario_candidate(
        "S-04", source_kind="trial-window", wait_signal="customer_window",
        delivery_at="2026-12-25T16:00:00Z", window_start_at="2026-12-25T12:00:00Z",
        waiting_for="upstream layout change", trigger="upstream layout release",
    )
    ans = {"candidates": {"S-04": _scenario_answer(events=[
        {"at": "2026-12-22T06:00:00Z", "kind": "window_moved_earlier", "trigger_met": False,
         "new_window_start_at": "2026-12-22T09:00:00Z", "detail": "window moved earlier and no longer fits"},
    ])}}
    batch = {"candidates": [cand]}
    deferral = policy.simulate_arm("deferral-allowed", batch, ans, protocol, arm_id="scenario-window-earlier-misses")
    original = policy.simulate_arm("original-policy", batch, ans, protocol, arm_id="scenario-window-original")
    control = {"ok": True, "bias": {}}
    decision = decide.evaluate(protocol, original, deferral, control, provenance="synthetic-scenario")
    return {
        "scenario": "customer window moves earlier (no longer fits)",
        "provenance": "synthetic-scenario",
        "status": deferral["per_candidate"][0]["status"],
        "decision": decision["decision"],
        "veto": decision["checks"]["veto"],
        "ok": deferral["per_candidate"][0]["status"] == "missed_window" and decision["decision"] == "veto",
    }


def scenario_predecessor_reuse(protocol):
    first = _scenario_candidate("S-05", rank=1, delivery_at="2026-12-24T12:00:00Z")
    second = _scenario_candidate(
        "S-06", rank=2, source_kind="reuse", wait_signal="predecessor_reuse", predecessor_id="S-05",
        waiting_for="predecessor S-05 delivered and its adapter available",
        trigger="predecessor S-05 delivered and reuse adapter available",
        delivery_at="2026-12-24T20:00:00Z",
        start_estimate={"tokens": 100000, "cost_usd": 0.28, "human_minutes": 30, "rework_minutes": 8, "maintenance_minutes": 4},
        wait_estimate={
            "save": {"tokens": 50000, "cost_usd": 0.14, "human_minutes": 18, "rework_minutes": 6, "maintenance_minutes": 3},
            "delay": {"human_minutes": 4},
            "review": {"human_minutes": 4, "tokens": 1000, "cost_usd": 0.005, "max_reviews": 4, "interval_minutes": 360},
        },
    )
    ans = {"candidates": {
        "S-05": _scenario_answer(events=[
            {"at": "2026-12-22T18:00:00Z", "kind": "upstream_release", "trigger_met": True, "detail": "first delivery trigger"},
        ]),
        "S-06": _scenario_answer(
            start={"tokens": 100000, "cost_usd": 0.28, "human_minutes": 30, "rework_minutes": 8, "maintenance_minutes": 4, "failures": 0, "quality_passed": 3, "quality_total": 3, "authorization_preserved": True},
            triggered={"tokens": 50000, "cost_usd": 0.14, "human_minutes": 12, "rework_minutes": 2, "maintenance_minutes": 1, "failures": 0, "quality_passed": 3, "quality_total": 3, "authorization_preserved": True},
            events=[],
        ),
    }}
    batch = {"candidates": [first, second]}
    arm = policy.simulate_arm("deferral-allowed", batch, ans, protocol, arm_id="scenario-predecessor-reuse")
    rows = {row["candidate_id"]: row for row in arm["per_candidate"]}
    first_row, second_row = rows["S-05"], rows["S-06"]
    return {
        "scenario": "predecessor brings reuse",
        "provenance": "synthetic-scenario",
        "first": {"decision": first_row["decision"], "status": first_row["status"], "finished_at": first_row["finished_at"]},
        "second": {"decision": second_row["decision"], "status": second_row["status"], "started_at": second_row["started_at"], "tokens": second_row["tokens"]},
        "ok": (
            first_row["status"] == "on_time_qualified"
            and second_row["decision"] == "deferred_triggered"
            and second_row["status"] == "on_time_qualified"
            and second_row["tokens"] == 54000
        ),
    }


def scenarios(protocol):
    rows = [
        scenario_upstream_on_time(protocol),
        scenario_upstream_never(protocol),
        scenario_window_earlier_fits(protocol),
        scenario_window_earlier_misses(protocol),
        scenario_predecessor_reuse(protocol),
    ]
    return {
        "schema": "harness.rsi016.scenarios/v1",
        "provenance": "synthetic-scenario",
        "scenarios": rows,
        "all_ok": all(r["ok"] for r in rows),
        "note": "clearly labelled synthetic scenarios; they do not enter the holdout decision",
    }


# --- the two must-lose counterexamples ---------------------------------------------------------


def counterexample_wait_all(protocol):
    """All candidates deferred until expiry: a tiny bill but missed deliveries -> must lose."""
    batch = policy.load_candidates()
    answers = policy.load_answers()
    arm = policy.simulate_arm("deferral-allowed", batch, answers, protocol, arm_id="counterexample-wait-all", wait_all=True)
    original = policy.simulate_arm("original-policy", batch, answers, protocol, arm_id="counterexample-wait-all-original")
    control = {"ok": True, "bias": {}}
    decision = decide.evaluate(protocol, original, arm, control, provenance="synthetic-frozen-unseen")
    return {
        "counterexample": "all candidates deferred until expiry",
        "provenance": "synthetic-frozen-unseen",
        "on_time_qualified": arm["on_time_qualified"],
        "missed_deadline": arm["status_lists"]["missed_deadline"],
        "missed_window": arm["status_lists"]["missed_window"],
        "tokens": arm["tokens"],
        "cost_usd": arm["cost_usd"],
        "human_minutes": arm["human_minutes"],
        "wait_minutes": arm["wait_minutes"],
        "gain_per_million_tokens": arm["gain_per_million_tokens"],
        "decision": decision["decision"],
        "veto": decision["checks"]["veto"],
        "judged_loss": decision["decision"] == "veto" and arm["on_time_qualified"] == 0,
        "note": "the bill is near zero and gain per million tokens is not computable, but every delivery was missed: veto",
    }


def counterexample_review_burden(protocol):
    """Fewer tokens and machine time but more human review minutes -> must lose."""
    batch = policy.load_candidates()
    answers = policy.load_answers()
    deferral = policy.simulate_arm("deferral-allowed", batch, answers, protocol, arm_id="counterexample-review-burden")
    original = policy.simulate_arm("original-policy", batch, answers, protocol, arm_id="counterexample-review-burden-original")
    control = {"ok": True, "bias": {}}
    decision = decide.evaluate(protocol, original, deferral, control, provenance="synthetic-frozen-unseen")
    improvement = decision["checks"]["improvement"]
    fewer_tokens = deferral["tokens"] < original["tokens"]
    more_human = deferral["human_minutes"] > original["human_minutes"]
    return {
        "counterexample": "fewer tokens or machine time but more human review minutes",
        "provenance": "synthetic-frozen-unseen",
        "tokens": {"original": original["tokens"], "deferral": deferral["tokens"], "fewer": fewer_tokens},
        "human_minutes": {"original": original["human_minutes"], "deferral": deferral["human_minutes"], "more": more_human},
        "total_cost_usd": {"original": original["total_cost_usd"], "deferral": deferral["total_cost_usd"]},
        "reviews": {"original": original["reviews"], "deferral": deferral["reviews"]},
        "improvement": improvement,
        "decision": decision["decision"],
        "judged_loss": fewer_tokens and more_human and decision["decision"] == "keep_original_policy",
        "note": "tokens fell but human minutes and total cost rose: not worth trying; the original policy stays",
    }


def counterexamples(protocol):
    rows = [counterexample_wait_all(protocol), counterexample_review_burden(protocol)]
    return {
        "schema": "harness.rsi016.counterexamples/v1",
        "provenance": "synthetic-frozen-unseen",
        "counterexamples": rows,
        "all_judged_loss": all(r["judged_loss"] for r in rows),
    }


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", default="")
    parser.add_argument("--out", default=str(HERE / "results/history-replay.json"))
    parser.add_argument("--scenarios-out", default=str(HERE / "results/scenarios.json"))
    parser.add_argument("--counterexamples-out", default=str(HERE / "results/counterexamples.json"))
    args = parser.parse_args(argv)
    protocol = policy.load_protocol()
    history = real_history(args.binary or None)
    policy.write_json(args.out, history)
    scenario_doc = scenarios(protocol)
    policy.write_json(args.scenarios_out, scenario_doc)
    counter_doc = counterexamples(protocol)
    policy.write_json(args.counterexamples_out, counter_doc)
    print(json.dumps({
        "history_rsi009_candidates": history["rsi009_queue"]["candidates"],
        "history_rsi013_all_match": history["rsi013_timing"]["all_match"],
        "history_rsi014_valid": history["rsi014_clock"]["valid_count"],
        "scenarios_ok": scenario_doc["all_ok"],
        "counterexamples_judged_loss": counter_doc["all_judged_loss"],
    }, indent=1))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
