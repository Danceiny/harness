#!/usr/bin/env python3
"""RSI-010 recheck: confirm or roll back the selected policy on the NEXT batch of unseen tasks.

The frozen protocol says: a winner is adopted only after it is rechecked on the next batch of new
unseen tasks and holds the quality floor and the margin there. This script applies that rule to
the next batch's measurements (same format as measurements.json):

  * decision is not "winner" (keep_original_policy / insufficient_evidence) -> the original policy
    stays in force; the recheck is recorded as `not_run_keep_original` (nothing to adopt);
  * decision is "winner" -> the winner arm's next-batch measurement must exist, be measured, pass
    the quality floor (min_passed of total, no screen hit), have known tokens/cost, within budget,
    verified net gain > 0 and beat the best other eligible arm by the margin. Otherwise the
    selection is rolled back to the original policy.

Every outcome carries the rollback conditions from the protocol. Standard library only.
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path

import decide as frozen

HERE = Path(__file__).resolve().parent
RECHECK_SCHEMA = "harness.rsi010.recheck/v1"


def recheck(protocol: dict, decision: dict, next_measurements: list[dict] | None) -> dict:
    """Apply the recheck rule to the next batch's measurements; return the recheck record."""
    selected = decision.get("selected_policy")
    rollback = protocol["rollback_conditions"]
    if decision.get("decision") != "winner" or not decision.get("winner"):
        return {
            "schema": RECHECK_SCHEMA,
            "protocol_sha256": frozen.protocol_sha256(),
            "status": "not_run_keep_original",
            "batch": "next batch of unseen tasks",
            "target": selected,
            "adopted": False,
            "rolled_back": False,
            "reasons": [
                f"the frozen rule on batch 1 gave {decision.get('decision')}; the original policy "
                f"{selected!r} stays in force, so there is no winner to recheck on the next batch",
            ],
            "rollback_conditions": rollback,
        }
    winner = decision["winner"]
    if not next_measurements:
        return {
            "schema": RECHECK_SCHEMA,
            "protocol_sha256": frozen.protocol_sha256(),
            "status": "insufficient_evidence",
            "batch": "next batch of unseen tasks",
            "target": winner,
            "adopted": False,
            "rolled_back": True,
            "reasons": [
                f"no measurement of {winner} on the next batch of unseen tasks: evidence is "
                "insufficient, so the selection is rolled back and the original policy stays in force",
            ],
            "rollback_conditions": rollback,
        }
    next_decision = frozen.decide(protocol, next_measurements)
    arms = {a["arm"]: a for a in next_decision["arms"]}
    arm = arms.get(winner)
    if arm is None:
        return {
            "schema": RECHECK_SCHEMA,
            "protocol_sha256": frozen.protocol_sha256(),
            "status": "insufficient_evidence",
            "batch": "next batch of unseen tasks",
            "target": winner,
            "adopted": False,
            "rolled_back": True,
            "reasons": [
                f"{winner} was not measured on the next batch: evidence is insufficient, rolled back "
                "to the original policy",
            ],
            "rollback_conditions": rollback,
        }
    if next_decision["decision"] == "winner" and next_decision["winner"] == winner:
        return {
            "schema": RECHECK_SCHEMA,
            "protocol_sha256": frozen.protocol_sha256(),
            "status": "confirmed",
            "batch": "next batch of unseen tasks",
            "target": winner,
            "adopted": True,
            "rolled_back": False,
            "reasons": [
                f"{winner} holds the quality floor and the margin on the next batch: "
                f"{arm['verified_net_gain_per_million_tokens']} verified net gain per million tokens",
            ],
            "arm": arm,
            "rollback_conditions": rollback,
        }
    return {
        "schema": RECHECK_SCHEMA,
        "protocol_sha256": frozen.protocol_sha256(),
        "status": "rolled_back",
        "batch": "next batch of unseen tasks",
        "target": winner,
        "adopted": False,
        "rolled_back": True,
        "reasons": [
            f"{winner} did not hold on the next batch (status {arm['status']}, next-batch decision "
            f"{next_decision['decision']} selected {next_decision['selected_policy']!r}): rolled back "
            "to the original policy",
        ]
        + arm["reasons"],
        "arm": arm,
        "rollback_conditions": rollback,
    }


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--decision", required=True)
    parser.add_argument("--next-measurements", default="", help="measurements JSON from the next batch")
    parser.add_argument("--protocol", default=str(HERE / "protocol.json"))
    parser.add_argument("--out", default="")
    args = parser.parse_args(argv)
    protocol = frozen.load_protocol(Path(args.protocol))
    decision = json.loads(Path(args.decision).read_text(encoding="utf-8"))
    next_measurements = (
        json.loads(Path(args.next_measurements).read_text(encoding="utf-8"))
        if args.next_measurements
        else None
    )
    record = recheck(protocol, decision, next_measurements)
    if args.out:
        Path(args.out).write_text(json.dumps(record, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(json.dumps({k: record[k] for k in ("status", "target", "adopted", "rolled_back", "reasons")}, indent=1))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
