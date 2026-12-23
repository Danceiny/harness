#!/usr/bin/env python3
"""RSI-016 (#92) measurements: run the two arms and the same-policy control on the frozen
holdout batch, and write results/measurements.json.

  original-policy    select the highest-ranked eligible candidate and start immediately
  deferral-allowed   defer at selection time when the timing policy says wait (RSI-014 clock)
  control            original-policy against itself: any metering difference is bias

The batch and the answers are frozen files (holdout/candidates.json, holdout/answers.json);
their sha256 and the protocol sha256 are recorded in the output. Everything is labelled
`synthetic-frozen-unseen`: no real model call, no money, no customer contact.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path

import decide
import policy

HERE = Path(__file__).resolve().parent
HOLDOUT = HERE / "holdout"


def _sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def build():
    protocol = policy.load_protocol()
    candidates = policy.load_candidates()
    answers = policy.load_answers()
    original = policy.simulate_arm("original-policy", candidates, answers, protocol, arm_id="original-policy")
    deferral = policy.simulate_arm("deferral-allowed", candidates, answers, protocol, arm_id="deferral-allowed")
    control = policy.run_control(candidates, answers, protocol)
    measurements = {
        "schema": "harness.rsi016.measurements/v1",
        "protocol_sha256": policy.protocol_sha256(),
        "batch": candidates["id"],
        "batch_sha256": _sha(HOLDOUT / "candidates.json"),
        "answers_sha256": _sha(HOLDOUT / "answers.json"),
        "provenance": candidates["provenance"],
        "observation_deadline": protocol["observation_deadline"],
        "budget": protocol["budget"],
        "original-policy": original,
        "deferral-allowed": deferral,
        "control": control,
    }
    return measurements


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", default=str(HERE / "results/measurements.json"))
    args = parser.parse_args(argv)
    measurements = build()
    policy.write_json(args.out, measurements)
    for arm in ("original-policy", "deferral-allowed"):
        row = measurements[arm]
        print(
            f"{arm}: on_time={row['on_time_qualified']}/{row['candidates_total']} "
            f"tokens={row['tokens']} cost={row['cost_usd']} human_min={row['human_minutes']} "
            f"total_cost={row['total_cost_usd']} wait_min={row['wait_minutes']} reviews={row['reviews']}"
        )
    print(f"control_ok={measurements['control']['ok']} bias={measurements['control']['bias']}")
    print(f"wrote {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
