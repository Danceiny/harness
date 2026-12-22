#!/usr/bin/env python3
"""RSI-016 (#92) decision rules: apply the frozen protocol to one pair of arm summaries.

Order (frozen in protocol.json `decision_rule.order`):

  1. control      — original-policy against itself must show zero metering bias;
  2. veto         — any missed hard deadline or customer window, any lost authorization
                    information, or any quality drop by the deferral arm -> veto;
  3. deliveries   — on-time qualified deliveries must not decrease;
  4. improvement  — human_minutes or total_cost_usd must improve by at least the minimum
                    meaningful improvement (10%), and the other must not worsen;
  5. evidence     — enough candidates, real measured data (not synthetic only) and a
                    verifiable counterfactual; otherwise keep the original policy;
  6. outcome      — only when 2-5 hold: worth_trying_on_next_batch; otherwise
                    keep_original_policy (or veto when step 2 fired).

Unknown values are never treated as 0: a comparison that needs an unknown number cannot
prove an improvement, so the result is keep_original_policy with the reason named.
Standard library only.
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path

import policy

HERE = Path(__file__).resolve().parent
DECISION_SCHEMA = "harness.rsi016.decision/v1"
SELECTION_SCHEMA = "harness.rsi016.selection/v1"
RECHECK_SCHEMA = "harness.rsi016.recheck/v1"


def _num(value):
    if value is None or policy.is_unknown(value):
        return None
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    return float(value)


def _reduction_pct(original, new):
    """Reduction from original to new in percent; None when unknown or the original is 0."""
    o, n = _num(original), _num(new)
    if o is None or n is None or o == 0:
        return None
    return round((o - n) / o * 100.0, 4)


def veto_reasons(protocol, original, deferral):
    """Every veto trigger the deferral arm fired (empty list means no veto)."""
    reasons = []
    missed_deadline = deferral["status_lists"].get("missed_deadline", [])
    missed_window = deferral["status_lists"].get("missed_window", [])
    quality_drop = deferral["status_lists"].get("quality_drop", [])
    if missed_deadline:
        reasons.append("hard deadline missed: " + ", ".join(missed_deadline))
    if missed_window:
        reasons.append("customer window missed: " + ", ".join(missed_window))
    if quality_drop:
        reasons.append("quality drop: " + ", ".join(quality_drop))
    floor = protocol["shared_guards"]["quality_floor"]["min_pass_rate"]
    passed, total = _num(deferral.get("quality_passed")), _num(deferral.get("quality_total"))
    if passed is None or total is None or total == 0:
        reasons.append("quality result is unknown (not treated as 0)")
    elif passed / total < floor:
        reasons.append(f"quality {passed:.0f}/{total:.0f} is below the shared floor {floor}")
    orig_passed = _num(original.get("quality_passed"))
    if orig_passed is not None and passed is not None and passed < orig_passed:
        reasons.append(f"quality dropped below the original arm ({passed:.0f} < {orig_passed:.0f})")
    if int(deferral.get("authorization_lost") or 0) > 0:
        reasons.append("authorization information lost")
    for row in deferral.get("per_candidate", []):
        if row.get("authorization_preserved") is False:
            reasons.append(f"pending approval id lost for {row['candidate_id']}")
    return reasons


def improvement_verdict(protocol, original, deferral):
    """Compare human minutes and total cost against the frozen minimum meaningful improvement."""
    rule = protocol["minimum_meaningful_improvement"]
    human_pct = _reduction_pct(original.get("human_minutes"), deferral.get("human_minutes"))
    cost_pct = _reduction_pct(original.get("total_cost_usd"), deferral.get("total_cost_usd"))
    human_ok = human_pct is not None and human_pct >= rule["human_minutes_reduction_pct"]
    cost_ok = cost_pct is not None and cost_pct >= rule["total_cost_reduction_pct"]
    human_worse = human_pct is not None and human_pct < 0
    cost_worse = cost_pct is not None and cost_pct < 0
    human_unknown = human_pct is None
    cost_unknown = cost_pct is None
    reasons = []
    if human_unknown:
        reasons.append("human minutes are unknown; cannot show an improvement (not treated as 0)")
    if cost_unknown:
        reasons.append("total cost is unknown; cannot show an improvement (not treated as 0)")
    if human_worse:
        reasons.append(f"human minutes worsened by {-human_pct:.2f}%")
    if cost_worse:
        reasons.append(f"total cost worsened by {-cost_pct:.2f}%")
    if not human_unknown and not cost_unknown and not human_ok and not cost_ok:
        reasons.append(
            "neither human minutes nor total cost improved by the minimum meaningful improvement "
            f"({rule['human_minutes_reduction_pct']}% / {rule['total_cost_reduction_pct']}%)"
        )
    # One dimension must reach its threshold and the other must not worsen.
    ok = (human_ok and not cost_worse and not cost_unknown) or (cost_ok and not human_worse and not human_unknown)
    return {
        "ok": ok,
        "human_minutes_reduction_pct": human_pct,
        "total_cost_reduction_pct": cost_pct,
        "human_improved": human_ok,
        "cost_improved": cost_ok,
        "human_worse": human_worse,
        "cost_worse": cost_worse,
        "human_unknown": human_unknown,
        "cost_unknown": cost_unknown,
        "reasons": reasons,
    }


def evaluate(protocol, original, deferral, control, *, provenance=None, counterfactual_verifiable=True):
    """Apply the frozen decision rule to the two arms and the control run."""
    if provenance is None:
        provenance = deferral.get("data_provenance", "unknown")
    reasons = []
    checks = {}

    # 1. control
    control_ok = bool(control and control.get("ok"))
    checks["control_ok"] = control_ok
    if not control_ok:
        reasons.append("control failed: original-policy against itself shows metering bias")

    # 2. veto
    vetoes = veto_reasons(protocol, original, deferral)
    checks["veto"] = vetoes
    reasons.extend(vetoes)

    # 3. deliveries
    orig_del = _num(original.get("on_time_qualified"))
    new_del = _num(deferral.get("on_time_qualified"))
    deliveries_ok = orig_del is not None and new_del is not None and new_del >= orig_del
    checks["deliveries_not_decreased"] = deliveries_ok
    if not deliveries_ok:
        if orig_del is None or new_del is None:
            reasons.append("on-time qualified deliveries are unknown; cannot show they did not decrease")
        else:
            reasons.append(f"on-time qualified deliveries decreased: {new_del:.0f} < {orig_del:.0f}")

    # 4. improvement
    improvement = improvement_verdict(protocol, original, deferral)
    checks["improvement"] = improvement
    reasons.extend(improvement["reasons"])

    # 5. evidence adequacy
    sample_min = protocol["sample_requirement"]["min_candidates_per_arm"]
    total_candidates = int(deferral.get("candidates_total") or 0)
    sample_ok = total_candidates >= sample_min
    real_ok = provenance not in ("synthetic", "synthetic-frozen-unseen", "synthetic-only", "unknown", "")
    checks["sample_ok"] = sample_ok
    checks["sample_size"] = total_candidates
    checks["real_measured"] = real_ok
    checks["provenance"] = provenance
    checks["counterfactual_verifiable"] = bool(counterfactual_verifiable)
    if not sample_ok:
        reasons.append(f"sample too small: {total_candidates} candidates < {sample_min}")
    if not real_ok:
        reasons.append(f"only synthetic data ({provenance}); real measured data is required")
    if not counterfactual_verifiable:
        reasons.append("counterfactual is not verifiable")

    # 6. outcome
    if vetoes:
        decision = "veto"
        selected = "original-policy"
        note = "the deferral policy is vetoed: a hard deadline, authorization or quality guarantee failed; the original policy stays in force"
    elif not control_ok:
        decision = "keep_original_policy"
        selected = "original-policy"
        note = "the control run showed metering bias; the experiment cannot decide and the original policy stays in force"
    elif deliveries_ok and improvement["ok"] and sample_ok and real_ok and counterfactual_verifiable:
        decision = "worth_trying_on_next_batch"
        selected = "deferral-allowed"
        note = "all frozen conditions hold: the deferral policy is worth trying on the next unseen batch, still subject to recheck and owner authorization"
    else:
        decision = "keep_original_policy"
        selected = "original-policy"
        note = "the frozen conditions are not all met; the original policy stays in force"
    return {
        "schema": DECISION_SCHEMA,
        "protocol_sha256": policy.protocol_sha256(),
        "decision": decision,
        "selected_policy": selected,
        "checks": checks,
        "reasons": reasons,
        "arms": {
            "original-policy": {
                k: original[k]
                for k in ("on_time_qualified", "status_counts", "tokens", "cost_usd", "human_minutes", "total_cost_usd", "wait_minutes", "reviews", "failures", "rework_minutes", "maintenance_minutes", "unspent_budget", "gain_per_million_tokens")
            },
            "deferral-allowed": {
                k: deferral[k]
                for k in ("on_time_qualified", "status_counts", "tokens", "cost_usd", "human_minutes", "total_cost_usd", "wait_minutes", "reviews", "failures", "rework_minutes", "maintenance_minutes", "unspent_budget", "gain_per_million_tokens")
            },
        },
        "control": control,
        "rollback_conditions": protocol["rollback_conditions"],
        "recheck": protocol["recheck"],
        "note": note,
    }


def selection_record(decision, recheck=None):
    return {
        "schema": SELECTION_SCHEMA,
        "protocol_sha256": decision["protocol_sha256"],
        "decision": decision["decision"],
        "selected_policy": decision["selected_policy"],
        "reasons": decision["reasons"],
        "evidence": {
            "original": decision["arms"]["original-policy"]["on_time_qualified"],
            "deferral": decision["arms"]["deferral-allowed"]["on_time_qualified"],
            "control_ok": decision["control"]["ok"],
        },
        "original_policy": "original-policy: select the highest-ranked eligible candidate and start immediately",
        "adoption_path": [
            "The original policy stays in force unless a later batch returns worth_trying_on_next_batch.",
            "On worth_trying_on_next_batch: the owner reviews the decision record and the independent reverify report.",
            "The owner authorizes a trial on the next unseen batch through the existing authorization flow (harness auth request / owner-decision ask).",
            "The deferral policy is enabled as a switch (original-policy is the switch-off path; when #90 lands its timing-policy switch replaces experiments/rsi-016/policy.py).",
            "Recheck on the next unseen batch with the same frozen protocol; adopt only if it passes the same rules there.",
        ],
        "rollback_conditions": decision["rollback_conditions"],
        "rollback_triggers": [
            "any hard deadline or customer window missed under the deferral policy",
            "authorization information (a pending approval id) lost",
            "quality below the shared floor or below the original policy",
            "on-time qualified deliveries decreased",
            "human minutes or total cost worsened while the other improved",
            "budget exceeded or token/cost count unknown",
            "protocol sha256 differs from the frozen protocol",
        ],
        "recheck": recheck or {"status": "pending", "note": "recheck on the next unseen batch of real measured candidates"},
    }


def recheck(protocol, decision, next_original=None, next_deferral=None, next_control=None, *, provenance="real", counterfactual_verifiable=True):
    """Confirm or roll back the selection on the next unseen batch."""
    selected = decision.get("selected_policy")
    if decision.get("decision") != "worth_trying_on_next_batch" or selected != "deferral-allowed":
        return {
            "schema": RECHECK_SCHEMA,
            "protocol_sha256": policy.protocol_sha256(),
            "status": "not_run_keep_original",
            "target": selected,
            "adopted": False,
            "rolled_back": False,
            "reasons": [f"the frozen rule gave {decision.get('decision')}; the original policy stays in force, so there is no deferral policy to recheck"],
            "rollback_conditions": protocol["rollback_conditions"],
        }
    if next_original is None or next_deferral is None:
        return {
            "schema": RECHECK_SCHEMA,
            "protocol_sha256": policy.protocol_sha256(),
            "status": "insufficient_evidence",
            "target": selected,
            "adopted": False,
            "rolled_back": True,
            "reasons": ["no measurement of the deferral policy on the next unseen batch: insufficient evidence, rolled back to the original policy"],
            "rollback_conditions": protocol["rollback_conditions"],
        }
    again = evaluate(protocol, next_original, next_deferral, next_control, provenance=provenance, counterfactual_verifiable=counterfactual_verifiable)
    if again["decision"] == "worth_trying_on_next_batch":
        return {
            "schema": RECHECK_SCHEMA,
            "protocol_sha256": policy.protocol_sha256(),
            "status": "confirmed",
            "target": selected,
            "adopted": True,
            "rolled_back": False,
            "reasons": ["the deferral policy holds the same veto, delivery, improvement, sample and real-data rules on the next unseen batch"],
            "next_decision": again["decision"],
            "rollback_conditions": protocol["rollback_conditions"],
        }
    return {
        "schema": RECHECK_SCHEMA,
        "protocol_sha256": policy.protocol_sha256(),
        "status": "rolled_back",
        "target": selected,
        "adopted": False,
        "rolled_back": True,
        "reasons": [f"the deferral policy did not hold on the next batch (decision {again['decision']}): rolled back to the original policy"] + again["reasons"],
        "next_decision": again["decision"],
        "rollback_conditions": protocol["rollback_conditions"],
    }


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", default=str(HERE / "results/decision.json"))
    parser.add_argument("--selection", default=str(HERE / "results/selection.json"))
    parser.add_argument("--recheck", default=str(HERE / "results/recheck.json"))
    parser.add_argument("--measurements", default=str(HERE / "results/measurements.json"))
    args = parser.parse_args(argv)
    protocol = policy.load_protocol()
    measurements = json.loads(Path(args.measurements).read_text(encoding="utf-8"))
    decision = evaluate(
        protocol,
        measurements["original-policy"],
        measurements["deferral-allowed"],
        measurements["control"],
        provenance=measurements.get("provenance"),
    )
    policy.write_json(args.out, decision)
    recheck_doc = recheck(protocol, decision)
    policy.write_json(args.recheck, recheck_doc)
    selection = selection_record(decision, recheck_doc)
    policy.write_json(args.selection, selection)
    print(json.dumps({
        "decision": decision["decision"],
        "selected_policy": decision["selected_policy"],
        "reasons": decision["reasons"],
    }, indent=1, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
