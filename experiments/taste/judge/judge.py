#!/usr/bin/env python3
"""Taste RSI T09 (#149) CLI: freeze / run / calibrate / report.

  python3 -B experiments/taste/judge/judge.py freeze [--amend --reason TEXT]
  python3 -B experiments/taste/judge/judge.py run --judge <name> [--split explore|holdout|all] [--json]
  python3 -B experiments/taste/judge/judge.py calibrate [--json]
  python3 -B experiments/taste/judge/judge.py report [--json]

Offline, standard library only, Python 3.9 compatible. No network, no model calls.
"""
from __future__ import annotations

import argparse
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import arena  # noqa: E402
import calibrate  # noqa: E402
import judges  # noqa: E402

RESULTS_DIR = os.path.join(HERE, "results")


def _emit(obj, as_json):
    if as_json:
        print(json.dumps(obj, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        print(arena.canonical_json(obj))


def cmd_freeze(args):
    try:
        bank = arena.freeze_bank(amend=args.amend, reason=args.reason, version=args.version)
    except arena.JudgeError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1
    counts = {}
    for item in bank["items"]:
        counts[item["split"]] = counts.get(item["split"], 0) + 1
    print("ok - bank %s version=%s items=%d explore=%d holdout=%d bank_sha256=%s" % (
        bank["id"], bank["version"], len(bank["items"]), counts.get("explore", 0),
        counts.get("holdout", 0), bank["bank_sha256"]))
    return 0


def cmd_run(args):
    try:
        record = arena.run_bank(args.judge, split=args.split)
        protocol = arena.load_protocol()
        bank = arena.load_bank()
        metrics = calibrate.evaluate(record, protocol, bank)
        verdict = calibrate.qualify(metrics, protocol, bank)
    except arena.JudgeError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1
    if args.json:
        _emit({"run": record, "metrics": metrics, "qualification": verdict}, True)
    else:
        print("ok - judge=%s split=%s status=%s agreement_appreciate=%s agreement_choose=%s left_rate=%s improvement_rate=%s" % (
            args.judge, args.split, verdict["status"],
            metrics["tasks"]["appreciate"]["agreement_rate"]["value"],
            metrics["tasks"]["choose"]["agreement_rate"]["value"],
            metrics["position_bias"]["left_rate"], metrics["improvement"]["improvement_rate"]))
    return 0


def cmd_calibrate(args):
    try:
        result = calibrate.calibrate_all(write=True)
    except arena.JudgeError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1
    if args.json:
        _emit(result, True)
    else:
        summary = result["qualification"]
        total = sum(len(names) for names in summary.values())
        print("ok - qualification table %s judges=%d" % (
            os.path.join(RESULTS_DIR, "qualification.json"), total))
        for status, names in summary.items():
            print("  %s: %s" % (status, ", ".join(names) if names else "-"))
    return 0


def cmd_report(args):
    try:
        result = calibrate.write_reports()
    except arena.JudgeError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1
    if args.json:
        _emit(result, True)
    else:
        print("ok - holdout report %s" % os.path.join(RESULTS_DIR, "holdout-report.md"))
    return 0


def build_parser():
    parser = argparse.ArgumentParser(prog="judge.py",
                                     description="Taste RSI T09 calibrated blind judge harness")
    sub = parser.add_subparsers(dest="command")
    p_freeze = sub.add_parser("freeze", help="freeze the item bank (refuses overwrite; --amend makes a new version)")
    p_freeze.add_argument("--amend", action="store_true")
    p_freeze.add_argument("--reason", default=None)
    p_freeze.add_argument("--version", default=None)
    p_freeze.set_defaults(func=cmd_freeze)
    p_run = sub.add_parser("run", help="run one stub judge on a split under the blind protocol")
    p_run.add_argument("--judge", required=True)
    p_run.add_argument("--split", default="all", choices=("explore", "holdout", "all"))
    p_run.add_argument("--json", action="store_true")
    p_run.set_defaults(func=cmd_run)
    p_cal = sub.add_parser("calibrate", help="calibrate every stub judge and write the qualification table")
    p_cal.add_argument("--json", action="store_true")
    p_cal.set_defaults(func=cmd_calibrate)
    p_rep = sub.add_parser("report", help="write the holdout report and the qualification table")
    p_rep.add_argument("--json", action="store_true")
    p_rep.set_defaults(func=cmd_report)
    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    if not getattr(args, "func", None):
        parser.print_help()
        return 2
    return args.func(args)


if __name__ == "__main__":
    raise SystemExit(main())
