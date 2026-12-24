#!/usr/bin/env python3
"""Taste RSI T10 (#150): offline synthetic rehearsal entrypoint.

Deterministic, seeded simulator for the pre-registered repeated-exposure protocol: generates a
participant-level dataset (participants x arms x exposure times T0, T1, T2, T3, T_re) under each
of the four planted scenarios plus the null control, then runs the protocol's analysis
(per-arm change, difference-in-differences vs no_glass, seeded participant bootstrap 95% CI, and
the pre-declared four-way classification).

  python3 -B experiments/taste/exposure/rehearse.py                 # all 5 scenarios, text table
  python3 -B experiments/taste/exposure/rehearse.py --scenario fatigue --seed 20261224 --json
  python3 -B experiments/taste/exposure/rehearse.py protocol        # protocol summary + pending status
  python3 -B experiments/taste/exposure/rehearse.py analyze --data <dataset.json>
  python3 -B experiments/taste/exposure/rehearse.py classify --text "..."

REHEARSAL ONLY. Every record is synthetic=true / simulated=true; status stays
pending_real_audience (待验证); a simulated participant or judge is never a human result
(禁止用模拟评委代替人类结果). No network, no model calls, no wall clock, no real personal data.
Standard library only; Python 3.9 compatible.
"""
from __future__ import annotations

import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import exposure  # noqa: E402

# Re-exported so callers can import rehearse.simulate / rehearse.rehearse_scenario directly.
simulate = exposure.simulate
analyze_dataset = exposure.analyze_dataset
rehearse_scenario = exposure.rehearse_scenario
rehearse_all = exposure.rehearse_all
classify_from_contrasts = exposure.classify_from_contrasts
protocol_summary = exposure.protocol_summary
load_protocol = exposure.load_protocol
ExposureError = exposure.ExposureError
SCENARIOS = exposure.SCENARIOS

INPUTS_PATH = os.path.join(HERE, "samples", "inputs.json")


def verify_inputs(repo_root=None, path=None):
    """Check the consumed T01/T05/T08/T09 frozen files against samples/inputs.json.

    Returns {"ok": bool, "mismatches": [...], "checked": N}. Raises ExposureError on a mismatch
    when `strict=True` (see `check_inputs`).
    """
    import hashlib
    import json
    repo_root = repo_root or REPO
    doc = exposure._read_json(path or INPUTS_PATH)
    mismatches = []
    checked = 0
    for name, entry in sorted(doc.get("inputs", {}).items()):
        target = os.path.join(repo_root, entry["path"])
        if not os.path.isfile(target):
            mismatches.append({"input": name, "path": entry["path"], "problem": "missing"})
            continue
        digest = hashlib.sha256(open(target, "rb").read()).hexdigest()
        checked += 1
        if digest != entry["sha256"]:
            mismatches.append({"input": name, "path": entry["path"], "problem": "sha256_changed",
                               "expected": entry["sha256"], "actual": digest})
    return {"ok": not mismatches, "checked": checked, "mismatches": mismatches}


def check_inputs(repo_root=None, path=None):
    result = verify_inputs(repo_root=repo_root, path=path)
    if not result["ok"]:
        raise exposure.ExposureError(
            "input_version_mismatch",
            "; ".join("%s:%s" % (m["input"], m["problem"]) for m in result["mismatches"]),
        )
    return result


COMMANDS = ("protocol", "rehearse", "analyze", "classify")


def main(argv=None):
    """Run the shared CLI (`protocol`, `rehearse`, `analyze`, `classify`).

    `rehearse.py --scenario fatigue --seed 7` is shorthand for `rehearse.py rehearse --scenario ...`.
    """
    args = list(sys.argv[1:] if argv is None else argv)
    if args and args[0] not in COMMANDS and args[0] not in ("-h", "--help"):
        args = ["rehearse"] + args
    return exposure.main(args)


if __name__ == "__main__":
    raise SystemExit(main())
