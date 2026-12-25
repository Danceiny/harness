#!/usr/bin/env python3
"""Taste RSI T11 (#151): injection decision under pre-declared rules.

`decide_injection(result, protocol)` -> {
  "decision": "enable_injection" | "keep_plain_no_injection" | "unknown_insufficient",
  "reasons": [{"rule", "detail"}], "owner_decision_required": bool, "auto_adopt": False, ...}

Rules are evaluated in the frozen order of `protocol.json` `decision.rules`:
  D-BRAND-REGRESSION  any trend-arm brand regression (violates an explicit brand rule, constraint
                      adherence below the floor, brand consistency check fails) -> keep_plain_no_injection
  D-INSUFFICIENT      primary metric unknown (no informative comparisons / empty sample) -> unknown_insufficient
  D-NO-GAIN           blind win rate does not meet the MMI -> keep_plain_no_injection
  D-SYNTHETIC-ONLY    synthetic/simulated only -> keep_plain_no_injection (never enable)
  D-SMALL-SAMPLE      fewer than min_sample_tasks -> keep_plain_no_injection
  D-JUDGE-NOT-QUALIFIED  judge not qualified under T09 (or no independent anchor) -> keep_plain_no_injection
  D-FAILURES          trend failure rate above the limit -> keep_plain_no_injection
  D-ENABLE            every earlier rule passed -> enable_injection (owner decision; never auto-adopt)

`enable_injection` only ever means "the evidence clears every gate; the owner decides whether to
adopt". `auto_adopt` is always false. A synthetic/simulated comparison can never enable injection.

Offline, stdlib only, Python 3.9 compatible.
"""
from __future__ import annotations

import protocol

STATUSES = ("enable_injection", "keep_plain_no_injection", "unknown_insufficient")


def _reason(rule_id, detail):
    return {"rule": rule_id, "detail": detail}


def _num(value):
    return value if isinstance(value, (int, float)) and not isinstance(value, bool) else None


def _judge_qualified(result):
    judge = result.get("judge") or {}
    return bool(judge.get("qualified")) and bool(judge.get("independent_anchor"))


def decide_injection(result, protocol_doc=None):
    protocol_doc = protocol_doc or protocol.load_protocol()
    cfg = protocol_doc["decision"]
    statuses = tuple(cfg["statuses"])
    reasons = []
    facts = {}

    arms = result.get("arms") or {}
    plain = arms.get("plain") or {}
    trend = arms.get("trend") or {}
    mmi = result.get("mmi") or {}
    n = int(plain.get("n_tasks", 0) or 0)
    synthetic = bool(result.get("synthetic")) or bool(result.get("simulated")) or bool((result.get("judge") or {}).get("simulated"))
    min_sample = int(cfg["min_sample_tasks"])
    adherence_floor = float(cfg["constraint_adherence_floor"])
    brand_floor = float(cfg["brand_consistency_floor"])
    max_failure = float(cfg["max_trend_failure_rate"])

    plain_win = _num((plain.get("blind_win_rate") or {}).get("value"))
    trend_win = _num((trend.get("blind_win_rate") or {}).get("value"))
    trend_adherence = _num((trend.get("constraint_adherence") or {}).get("value"))
    plain_adherence = _num((plain.get("constraint_adherence") or {}).get("value"))
    trend_failure_rate = _num((trend.get("failure_rate") or {}).get("value"))
    facts = {
        "n_tasks": n, "min_sample_tasks": min_sample,
        "plain_win_rate": plain_win, "trend_win_rate": trend_win,
        "plain_constraint_adherence": plain_adherence, "trend_constraint_adherence": trend_adherence,
        "trend_failure_rate": trend_failure_rate,
        "mmi_outcome": mmi.get("outcome"), "mmi_meaningful_gain": bool(mmi.get("meaningful_gain")),
        "absolute_margin": mmi.get("absolute_margin"), "relative_change_pct": mmi.get("relative_change_pct"),
        "synthetic": synthetic, "judge_qualified": _judge_qualified(result),
        "trend_brand_violations": list(trend.get("brand_violations") or []),
        "trend_violations": list(trend.get("violations") or []),
        "trend_brand_regression": bool(trend.get("brand_regression")),
    }

    failed_gates = []

    # 1. Brand regression (checked first: closes injection even if the win rate improved).
    brand_problems = []
    if trend.get("brand_violations"):
        brand_problems.append("trend arm has brand rule violations on tasks: %s" % ", ".join(
            v["task_id"] for v in trend["brand_violations"]))
    if trend_adherence is not None and trend_adherence < adherence_floor:
        brand_problems.append("trend constraint adherence %.4f is below the floor %.2f" % (trend_adherence, adherence_floor))
    if trend.get("brand_regression") and trend.get("violations"):
        brand_problems.append("trend arm violates explicit requirements on tasks: %s" % ", ".join(
            v["task_id"] for v in trend["violations"]))
    if trend.get("brand_consistency_ok") is False and not brand_problems:
        brand_problems.append("trend brand consistency check failed")
    if brand_problems:
        failed_gates.append("D-BRAND-REGRESSION")
        reasons.extend(_reason("D-BRAND-REGRESSION", detail) for detail in brand_problems)
        return _finish("keep_plain_no_injection", reasons, facts, protocol_doc, failed_gates, result)

    # 2. Primary metric unknown -> unknown_insufficient.
    if plain_win is None or trend_win is None or mmi.get("outcome") == "unknown" or n == 0:
        failed_gates.append("D-INSUFFICIENT")
        reasons.append(_reason("D-INSUFFICIENT", "primary metric is unknown: no informative comparisons or empty sample (mmi_outcome=%s)" % (mmi.get("outcome"),)))
        return _finish("unknown_insufficient", reasons, facts, protocol_doc, failed_gates, result)

    # 3. No meaningful gain -> keep plain, no injection.
    if not mmi.get("meaningful_gain") or mmi.get("outcome") == "no_meaningful_gain":
        failed_gates.append("D-NO-GAIN")
        detail = "trend blind win rate %.4f vs plain %.4f: absolute margin %+.4f (need >= +%.2f), relative change %s (need >= %.1f%%): %s" % (
            trend_win, plain_win, (trend_win - plain_win), float(protocol_doc["minimum_meaningful_improvement"]["primary"]["min_absolute_margin"]),
            mmi.get("relative_change_pct"), float(protocol_doc["minimum_meaningful_improvement"]["primary"]["min_relative_change_pct"]),
            "MMI not met" if mmi.get("outcome") == "no_meaningful_gain" else "inconclusive")
        reasons.append(_reason("D-NO-GAIN", detail))
        return _finish("keep_plain_no_injection", reasons, facts, protocol_doc, failed_gates, result)

    # 4. Synthetic / simulated only -> never enable.
    if synthetic:
        failed_gates.append("D-SYNTHETIC-ONLY")
        reasons.append(_reason("D-SYNTHETIC-ONLY", "comparison is synthetic/simulated only (synthetic=%s, simulated=%s, judge.simulated=%s): synthetic-only results can never enable injection" % (
            bool(result.get("synthetic")), bool(result.get("simulated")), bool((result.get("judge") or {}).get("simulated")))))
        return _finish("keep_plain_no_injection", reasons, facts, protocol_doc, failed_gates, result)

    # 5. Small sample -> never enable.
    if n < min_sample:
        failed_gates.append("D-SMALL-SAMPLE")
        reasons.append(_reason("D-SMALL-SAMPLE", "sample too small: %d tasks < %d required" % (n, min_sample)))
        return _finish("keep_plain_no_injection", reasons, facts, protocol_doc, failed_gates, result)

    # 6. Judge not qualified under T09 -> never enable.
    if not _judge_qualified(result):
        failed_gates.append("D-JUDGE-NOT-QUALIFIED")
        reasons.append(_reason("D-JUDGE-NOT-QUALIFIED", "judge %r is not qualified under T09 rules (qualified=%s, independent_anchor=%s)" % (
            (result.get("judge") or {}).get("judge"), (result.get("judge") or {}).get("qualified"),
            (result.get("judge") or {}).get("independent_anchor"))))
        return _finish("keep_plain_no_injection", reasons, facts, protocol_doc, failed_gates, result)

    # 7. Failures above the limit -> never enable.
    if trend_failure_rate is None or trend_failure_rate > max_failure + 1e-12:
        failed_gates.append("D-FAILURES")
        reasons.append(_reason("D-FAILURES", "trend failure rate %s exceeds the limit %.2f" % (trend_failure_rate, max_failure)))
        return _finish("keep_plain_no_injection", reasons, facts, protocol_doc, failed_gates, result)

    # 8. Every gate passed: the evidence clears the bar; the owner decides (never auto-adopt).
    reasons.append(_reason("D-ENABLE", "every pre-declared gate passed: non-synthetic, n=%d >= %d, qualified independent judge, no brand regression, constraint adherence %.4f, MMI met (absolute %+.4f, relative %s%%), trend failure rate %.4f" % (
        n, min_sample, trend_adherence if trend_adherence is not None else -1.0,
        (trend_win - plain_win), mmi.get("relative_change_pct"), trend_failure_rate if trend_failure_rate is not None else -1.0)))
    reasons.append(_reason("D-OWNER-DECISION", "adoption is an owner decision: 采用仍由原流程控制; this harness never auto-adopts or auto-promotes"))
    return _finish("enable_injection", reasons, facts, protocol_doc, failed_gates, result)


def _all_failed_gates(result, protocol_doc):
    """Every gate that fails on this result (diagnostic; the decision uses the first failing gate)."""
    cfg = protocol_doc["decision"]
    arms = result.get("arms") or {}
    plain = arms.get("plain") or {}
    trend = arms.get("trend") or {}
    mmi = result.get("mmi") or {}
    n = int(plain.get("n_tasks", 0) or 0)
    synthetic = bool(result.get("synthetic")) or bool(result.get("simulated")) or bool((result.get("judge") or {}).get("simulated"))
    trend_adherence = _num((trend.get("constraint_adherence") or {}).get("value"))
    trend_failure_rate = _num((trend.get("failure_rate") or {}).get("value"))
    failed = []
    if (trend.get("brand_violations") or trend.get("brand_regression")
            or (trend_adherence is not None and trend_adherence < float(cfg["constraint_adherence_floor"]))):
        failed.append("D-BRAND-REGRESSION")
    if _num((plain.get("blind_win_rate") or {}).get("value")) is None or _num((trend.get("blind_win_rate") or {}).get("value")) is None or mmi.get("outcome") == "unknown" or n == 0:
        failed.append("D-INSUFFICIENT")
    if not mmi.get("meaningful_gain") or mmi.get("outcome") == "no_meaningful_gain":
        failed.append("D-NO-GAIN")
    if synthetic:
        failed.append("D-SYNTHETIC-ONLY")
    if n < int(cfg["min_sample_tasks"]):
        failed.append("D-SMALL-SAMPLE")
    if not _judge_qualified(result):
        failed.append("D-JUDGE-NOT-QUALIFIED")
    if trend_failure_rate is None or trend_failure_rate > float(cfg["max_trend_failure_rate"]) + 1e-12:
        failed.append("D-FAILURES")
    return failed


def _finish(decision, reasons, facts, protocol_doc, failed_gates=None, result=None):
    if decision not in STATUSES:
        raise protocol.CreationError("invalid_decision", "unknown decision %r" % (decision,))
    all_failed = _all_failed_gates(result, protocol_doc) if result is not None else list(failed_gates or [])
    return {
        "schema": "harness.taste.creation.decision/v1",
        "decision": decision,
        "reasons": reasons,
        "failed_gates": all_failed,
        "first_failing_gate": all_failed[0] if all_failed else None,
        "facts": facts,
        "owner_decision_required": True,
        "auto_adopt": False,
        "note": "采用仍由原流程控制：adoption is an owner decision, never automatic; a synthetic/simulated comparison can never enable injection",
        "protocol_sha256": protocol_doc.get("protocol_sha256"),
        "rules": [rule["id"] for rule in protocol_doc["decision"]["rules"]],
    }
