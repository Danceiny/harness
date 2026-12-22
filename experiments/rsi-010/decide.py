#!/usr/bin/env python3
"""RSI-010 frozen-rule checker: decide between the three selection arms under the pre-declared protocol.

Reads protocol.json (frozen BEFORE the run; its sha256 is recorded in every decision), takes one
measurement per arm and applies the rules in a fixed order:

  1. budget        — an arm that spent more than `budget.per_arm_model_usd` or evaluated more than
                     `budget.per_arm_candidates` candidates is ineligible (cannot win);
  2. quality floor — a candidate that passed fewer than `quality_floor.min_passed` of
                     `quality_floor.total` unseen tasks, or hit a counterexample screen, is ineligible;
  3. unknown cost  — an arm whose token or cost count is unknown (null) is insufficient evidence:
                     it cannot win and the original policy stays in force;
  4. failure cost  — failed attempts (exit != 0, timed out, max turns, max budget, unknown cost)
                     are charged: failure_cost_points = weight * failed / total attempts;
  5. verified net gain — (candidate_passed - baseline_passed) - failure_cost_points; only a
                     strictly positive gain is eligible;
  6. per million tokens — verified_net_gain_points / (total_tokens / 1_000_000); tokens are
                     input + cache_read + output of candidate search attempts plus meta calls,
                     each counted once; split changes are merged by stable id and counted once;
  7. winner        — the eligible arm with the highest verified net gain per million tokens, if it
                     beats the best other eligible arm by at least `win_condition.margin`;
                     otherwise keep the original policy;
  8. insufficient  — no measured arm, or every arm has unknown cost/tokens: `insufficient_evidence`,
                     the original policy stays in force.

The decision is always written with the protocol sha256, the arm measurements, the reasons, the
selection record and the rollback conditions. Standard library only.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROTOCOL = HERE / "protocol.json"
DECISION_SCHEMA = "harness.rsi010.decision/v1"
SELECTION_SCHEMA = "harness.rsi010.selection/v1"

FAILURE_SUBTYPES = {"timed_out", "error_max_turns", "error_max_budget_usd"}


def protocol_sha256(path: Path | None = None) -> str:
    return hashlib.sha256(Path(path or PROTOCOL).read_bytes()).hexdigest()


def load_protocol(path: Path | None = None) -> dict:
    return json.loads(Path(path or PROTOCOL).read_text(encoding="utf-8"))


def merge_split_changes(changes: list[dict]) -> list[dict]:
    """Merge changes split across entries or files by stable id; the same change counts once.

    A change's stable id is its `id` when present (a Gear playbook entry id `entry_…`), else a
    digest of its normalised text. A change that appears in two places (same id, or the same text
    in two split entries) is merged into the first occurrence: the union of its `paths` and
    `rounds`, one count, and the earlier `first_seen` kept.
    """
    merged: dict[str, dict] = {}
    order: list[str] = []
    for change in changes or []:
        text = str(change.get("text", "")).strip()
        key = str(change.get("id") or "")
        if not key:
            normalised = " ".join(text.lower().split())
            key = "text:" + hashlib.sha256(normalised.encode("utf-8")).hexdigest()[:16]
        if key in merged:
            existing = merged[key]
            existing["paths"] = sorted(set(existing.get("paths", [])) | set(change.get("paths", [])))
            existing["rounds"] = sorted(set(existing.get("rounds", [])) | set(change.get("rounds", [])))
            existing["duplicates_merged"] = existing.get("duplicates_merged", 0) + 1
        else:
            merged[key] = {
                "id": key,
                "text": text,
                "paths": sorted(set(change.get("paths", []))),
                "rounds": sorted(set(change.get("rounds", []))),
                "duplicates_merged": 0,
            }
            order.append(key)
    return [merged[key] for key in order]


def count_tokens(tokens: dict | None) -> int | None:
    """Total tokens of one arm: input + cache_read + output, each counted once.

    Returns None when any of the three counters is missing (unknown is not zero).
    """
    if not isinstance(tokens, dict):
        return None
    total = 0
    for key in ("input", "cache_read", "output"):
        value = tokens.get(key)
        if not isinstance(value, (int, float)) or isinstance(value, bool) or value < 0:
            return None
        total += int(value)
    return total


def attempt_stats(attempts: list[dict]) -> dict:
    """Failure accounting: an attempt that errored, timed out, hit a cap or has unknown cost failed."""
    total = len(attempts or [])
    failed = 0
    for attempt in attempts or []:
        subtype = attempt.get("subtype") or ""
        bad = (
            attempt.get("timed_out") is True
            or subtype in FAILURE_SUBTYPES
            or attempt.get("is_error") is True
            or attempt.get("exit") not in (0, None)
            or attempt.get("cost_usd") is None
        )
        if bad:
            failed += 1
    return {"attempts": total, "failed": failed, "failed_rate": (failed / total) if total else None}


def evaluate_arm(arm_id: str, measurement: dict, protocol: dict) -> dict:
    """Apply the frozen rules to one arm's measurement. Returns the arm record with eligibility."""
    rules = protocol
    budget = rules["budget"]
    floor = rules["quality_floor"]
    weight = rules["failure_cost"]["weight_points_per_failed_attempt_rate"]
    reasons: list[str] = []
    ineligible: list[str] = []
    insufficient: list[str] = []

    measured = measurement.get("measured", False)
    simulated = bool(measurement.get("simulated", False))
    if not measured:
        insufficient.append("no measured run on the unseen batch (only a queue-derived or simulated projection)")
        return {
            "arm": arm_id,
            "measured": False,
            "simulated": simulated,
            "eligible": False,
            "status": "insufficient_evidence",
            "reasons": reasons + insufficient,
            "tokens_total": None,
            "verified_net_gain_points": None,
            "verified_net_gain_per_million_tokens": None,
            "failure_cost_points": None,
            "evidence_ids": [],
        }

    baseline_passed = int(measurement.get("baseline_passed", 0))
    candidate_passed = int(measurement.get("candidate_passed", 0))
    total = int(measurement.get("total", floor["total"]))
    tokens_total = count_tokens(measurement.get("tokens"))
    cost_usd = measurement.get("cost_usd")
    candidates = int(measurement.get("candidates_evaluated", 1))
    spend = measurement.get("model_spend_usd")
    screens = measurement.get("screens_hit") or []

    # 1. budget
    if candidates > budget["per_arm_candidates"]:
        ineligible.append(
            f"evaluated {candidates} candidates; the per-arm budget allows at most {budget['per_arm_candidates']}"
        )
    if isinstance(spend, (int, float)) and spend > budget["per_arm_model_usd"]:
        ineligible.append(f"spent ${spend:.4f}; the per-arm budget is ${budget['per_arm_model_usd']:.2f}")
    elif spend is None:
        insufficient.append("model spend is unknown (not zero)")
    # 2. quality floor
    if candidate_passed < floor["min_passed"] or total < floor["total"]:
        ineligible.append(
            f"passed {candidate_passed}/{total}; the quality floor is {floor['min_passed']}/{floor['total']}"
        )
    if screens:
        ineligible.append("counterexample screen hit: " + ", ".join(str(s) for s in screens))
    # 3. unknown cost / tokens
    if tokens_total is None:
        insufficient.append("token count is unknown (not zero)")
    if cost_usd is None:
        insufficient.append("cost is unknown (not zero)")
    # 4. failure cost
    stats = attempt_stats(measurement.get("attempts") or [])
    failure_cost = round(weight * (stats["failed_rate"] or 0.0), 4) if stats["attempts"] else 0.0
    # 5. verified net gain
    gain = (candidate_passed - baseline_passed) - failure_cost
    if gain <= 0:
        ineligible.append(
            f"verified net gain {gain:+.2f} points is not positive "
            f"({candidate_passed - baseline_passed:+d} passed, failure cost {failure_cost:.2f})"
        )
    # 6. per million tokens
    per_mtok = round(gain / (tokens_total / 1_000_000), 4) if tokens_total else None
    if tokens_total == 0:
        insufficient.append("no tokens metered; per-million-token gain is undefined")

    if insufficient:
        status = "insufficient_evidence"
    elif ineligible:
        status = "ineligible"
    else:
        status = "eligible"
    reasons.extend(insufficient + ineligible)
    return {
        "arm": arm_id,
        "measured": True,
        "simulated": simulated,
        "eligible": status == "eligible",
        "status": status,
        "candidate_passed": candidate_passed,
        "baseline_passed": baseline_passed,
        "total": total,
        "pass_rate": round(candidate_passed / total, 4) if total else None,
        "tokens_total": tokens_total,
        "cost_usd": cost_usd,
        "model_spend_usd": spend,
        "candidates_evaluated": candidates,
        "attempts": stats,
        "failure_cost_points": failure_cost,
        "verified_net_gain_points": round(gain, 4),
        "verified_net_gain_per_million_tokens": per_mtok,
        "screens_hit": screens,
        "human_interventions": int(measurement.get("human_interventions", 0)),
        "evidence_ids": measurement.get("evidence_ids") or [],
        "merged_changes": merge_split_changes(measurement.get("changes") or []),
        "reasons": reasons,
    }


def decide(protocol: dict, measurements: list[dict]) -> dict:
    """Apply the frozen win condition to all arms; return the decision record."""
    arms = [evaluate_arm(m["arm"], m, protocol) for m in measurements]
    eligible = [a for a in arms if a["eligible"]]
    eligible.sort(key=lambda a: a["verified_net_gain_per_million_tokens"], reverse=True)
    margin = protocol["win_condition"]["margin"]
    winner = None
    if eligible:
        best = eligible[0]
        second = eligible[1]["verified_net_gain_per_million_tokens"] if len(eligible) > 1 else None
        if second is None or (best["verified_net_gain_per_million_tokens"] - second) >= margin:
            winner = best["arm"]
        else:
            eligible[0]["reasons"].append(
                f"best arm {best['arm']} leads the next eligible arm by less than the margin {margin}"
            )
    measured = [a for a in arms if a["measured"]]
    if winner is not None:
        decision = "winner"
        selected = winner
    elif not measured or all(a["status"] == "insufficient_evidence" for a in measured):
        decision = "insufficient_evidence"
        selected = protocol.get("original_policy", "original-policy")
    else:
        decision = "keep_original_policy"
        selected = protocol.get("original_policy", "original-policy")
    return {
        "schema": DECISION_SCHEMA,
        "protocol_sha256": protocol_sha256(),
        "decision": decision,
        "selected_policy": selected,
        "winner": winner,
        "arms": arms,
        "rollback_conditions": protocol["rollback_conditions"],
        "recheck": protocol["recheck"],
        "note": "Decision by the frozen rule checker; an arm without a measured run on the unseen batch cannot win, and insufficient evidence keeps the original policy.",
    }


def selection_record(decision: dict, recheck: dict | None = None) -> dict:
    """The durable selection record: what was selected, on what evidence, and how to roll back."""
    return {
        "schema": SELECTION_SCHEMA,
        "protocol_sha256": decision["protocol_sha256"],
        "decision": decision["decision"],
        "selected_policy": decision["selected_policy"],
        "winner": decision["winner"],
        "evidence": [
            {"arm": a["arm"], "status": a["status"], "evidence_ids": a.get("evidence_ids", [])}
            for a in decision["arms"]
        ],
        "rollback_conditions": decision["rollback_conditions"],
        "recheck": recheck or {"status": "pending", "note": "recheck on the next batch of unseen tasks"},
    }


def main(argv=None) -> int:
    global PROTOCOL
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--measurements", required=True, help="JSON file: list of arm measurements")
    parser.add_argument("--protocol", default=str(PROTOCOL))
    parser.add_argument("--out", default="", help="write the decision JSON here")
    parser.add_argument("--record", default="", help="write the selection record JSON here")
    parser.add_argument("--recheck", default="", help="optional recheck JSON to embed in the record")
    args = parser.parse_args(argv)
    protocol = load_protocol(Path(args.protocol))
    PROTOCOL = Path(args.protocol)
    measurements = json.loads(Path(args.measurements).read_text(encoding="utf-8"))
    decision = decide(protocol, measurements)
    if args.out:
        Path(args.out).write_text(json.dumps(decision, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    if args.record:
        recheck = json.loads(Path(args.recheck).read_text(encoding="utf-8")) if args.recheck else None
        record = selection_record(decision, recheck)
        Path(args.record).write_text(json.dumps(record, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(json.dumps({"decision": decision["decision"], "selected_policy": decision["selected_policy"],
                      "arms": [{"arm": a["arm"], "status": a["status"],
                                "per_mtok": a.get("verified_net_gain_per_million_tokens")} for a in decision["arms"]]},
                     indent=1))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
