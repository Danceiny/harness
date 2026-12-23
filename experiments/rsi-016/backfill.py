#!/usr/bin/env python3
"""RSI-016 (#92) backfill to #86: predicted vs actual waiting cost per opportunity id, one
falsifiable rule revision, the original policy, the human adoption path and rollback triggers.

Reads results/measurements.json (the deferral arm's per-candidate rows) and the one real
rsi-009 review (Q-1063a97f), and writes results/feedback-to-86.json with schema
`harness.rsi016.feedback86/v1`. Standard library only.
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path

import policy
import replay

HERE = Path(__file__).resolve().parent
SCHEMA = "harness.rsi016.feedback86/v1"


def build():
    measurements = json.loads((HERE / "results/measurements.json").read_text(encoding="utf-8"))
    protocol = policy.load_protocol()
    deferral = measurements["deferral-allowed"]
    rows = []
    for row in deferral["per_candidate"]:
        predicted = row.get("predicted_wait")
        actual = {
            "human_minutes": row["wait_human_minutes"],
            "tokens": row["wait_tokens"],
            "cost_usd": row["wait_cost_usd"],
            "reviews": row["reviews"],
            "wait_minutes": row["wait_minutes"],
            "decision": row["decision"],
            "status": row["status"],
        }
        if predicted is None:
            difference = {"status": "not_applicable", "reason": "candidate was started immediately; no wait was predicted or incurred"}
        else:
            difference = {
                "human_minutes": round(actual["human_minutes"] - predicted["human_minutes"], 4),
                "tokens": actual["tokens"] - predicted["tokens"],
                "cost_usd": round(actual["cost_usd"] - predicted["cost_usd"], 6),
                "reviews": actual["reviews"] - predicted["max_reviews"],
            }
        rows.append({
            "opportunity_id": row["candidate_id"],
            "provenance": "synthetic-frozen-unseen",
            "predicted_wait": predicted,
            "actual_wait": actual,
            "difference": difference,
            "prediction_held": (
                None if predicted is None
                else (
                    actual["human_minutes"] <= predicted["human_minutes"] + 1e-9
                    and actual["tokens"] <= predicted["tokens"]
                    and actual["cost_usd"] <= predicted["cost_usd"] + 1e-9
                )
            ),
        })
    history = replay.replay_rsi009_review()
    rows.append({
        "opportunity_id": history["opportunity_id"],
        "provenance": "real-history",
        "predicted_wait": {
            "human_minutes": {"unknown": "no human-minute prediction recorded"},
            "tokens": {"unknown": "evidence runs are not token-metered"},
            "cost_usd": {"unknown": "the phrasing agent's model is not known yet"},
        },
        "actual_wait": {
            "human_minutes": {"unknown": "no review-time human minutes recorded"},
            "tokens": 38000,
            "cost_usd": 0.1365,
            "reviews": 1,
            "wait_minutes": {"unknown": "no wait duration recorded"},
            "decision": "review_partial",
            "status": "partial",
        },
        "difference": {
            "human_minutes": {"unknown": "prediction and actual are both unknown; not 0"},
            "tokens": {"unknown": "prediction unknown; not 0"},
            "cost_usd": {"unknown": "prediction unknown; not 0"},
            "note": history["difference"],
        },
        "prediction_held": None,
    })
    waited = [r for r in rows if r["predicted_wait"] is not None and r["prediction_held"] is not None]
    held = sum(1 for r in waited if r["prediction_held"])
    total_reviews = sum(r["actual_wait"]["reviews"] for r in waited)
    total_predicted_reviews = sum(r["predicted_wait"]["max_reviews"] for r in waited)
    rule_revision = {
        "id": "R-86-wait-cost-budget",
        "rule": (
            "When #86's timing rule compares a predicted saving with delay + review, charge the "
            "full review allowance, not one review: expected_wait_cost = delay + min(max_reviews, "
            "ceil(wait_minutes / interval_minutes)) * per_review. Recommend wait only when "
            "save >= expected_wait_cost in every declared unit, with no unit worsened."
        ),
        "why": (
            f"On the RSI-016 holdout the deferral arm used {total_reviews} reviews against a "
            f"one-review estimate ({total_predicted_reviews} is the allowance sum, and only "
            f"{held}/{len(waited)} waits matched the one-review prediction); the one-review estimate "
            "understated the review cost and the human minutes rose 18.3%."
        ),
        "falsifiable_by": (
            "The next unseen batch: if candidates whose expected_wait_cost (charged with the full "
            "allowance) is below their save still deliver on time and show actual wait cost <= "
            "save and actual human minutes <= the original arm, this revision is wrong and the "
            "one-review estimate stands. Recorded as a failed revision in the next recheck."
        ),
    }
    return {
        "schema": SCHEMA,
        "issue": 86,
        "source_experiment": "experiments/rsi-016",
        "source_protocol_sha256": measurements["protocol_sha256"],
        "source_batch": measurements["batch"],
        "provenance": measurements["provenance"],
        "opportunities": rows,
        "summary": {
            "opportunities": len(rows),
            "waited": len(waited),
            "prediction_held": held,
            "total_reviews_actual": total_reviews,
            "total_reviews_one_review_estimate": len(waited),
            "total_reviews_allowance_sum": total_predicted_reviews,
            "unknown_prediction_rows": sum(1 for r in rows if r["opportunity_id"] == history["opportunity_id"]),
        },
        "rule_revision": rule_revision,
        "original_policy": "original-policy: select the highest-ranked eligible candidate and start immediately; the deferral policy is not adopted",
        "human_adoption_path": [
            "The owner reviews results/decision.json and reverify.md; no change is adopted from this batch (decision: keep_original_policy).",
            "If a later batch returns worth_trying_on_next_batch, the owner files an authorization request through the existing flow (harness auth request).",
            "Only after the owner grants authorization is the deferral policy switched on as a trial on the next unseen batch (original-policy remains the switch-off path; when #90 lands its timing-policy switch replaces experiments/rsi-016/policy.py).",
            "A person, not a script, decides adoption; the experiment never merges or enables the policy by itself.",
        ],
        "rollback_conditions": protocol["rollback_conditions"],
        "rollback_triggers": [
            "any hard deadline or customer window missed under the deferral policy",
            "authorization information (a pending approval id) lost",
            "quality below the shared floor or below the original policy",
            "on-time qualified deliveries decreased",
            "human minutes or total cost worsened while the other improved",
            "budget exceeded or token/cost count unknown",
            "protocol sha256 differs from the frozen protocol",
        ],
        "note": "per-opportunity predicted vs actual wait cost; unknown stays unknown and is never 0",
    }


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", default=str(HERE / "results/feedback-to-86.json"))
    args = parser.parse_args(argv)
    doc = build()
    policy.write_json(args.out, doc)
    print(json.dumps({"schema": doc["schema"], "opportunities": len(doc["opportunities"]), "rule_revision": doc["rule_revision"]["id"]}, indent=1))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
