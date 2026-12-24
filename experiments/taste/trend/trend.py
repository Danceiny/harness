#!/usr/bin/env python3
"""Taste RSI T07 (#147) CLI: assess / replay / trace / protocol.

  python3 -B experiments/taste/trend/trend.py assess --key '{"style":"glassmorphism","audience":"public_web","region":"global","window":"2024-2026"}' --signals <file.json> --now 2026-12-24T12:00:00Z [--json] [--with-trace]
  python3 -B experiments/taste/trend/trend.py replay --glassmorphism [--t02 <dir>] [--t05 <dir>] [--now <t>] [--json]
  python3 -B experiments/taste/trend/trend.py trace --key ... --signals <file.json> --now ... [--json]
  python3 -B experiments/taste/trend/trend.py protocol [--check]

The --signals file is either a bare JSON list of signals or a sample object
{key, now, signals, ...} (key/now on the command line override the sample's).
Also accepts samples/<name>.json. Offline, stdlib only, Python 3.9 compatible, no wall clock.
"""
from __future__ import annotations

import argparse
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import replay as replay_mod  # noqa: E402
import table  # noqa: E402
import trend_protocol as tp  # noqa: E402

SAMPLES_DIR = os.path.join(HERE, "samples")


def _emit(obj, as_json):
    if as_json:
        print(json.dumps(obj, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        print(json.dumps(obj, sort_keys=True, ensure_ascii=False))


def _load_signals_file(path):
    """Return (signals, embedded_key, embedded_now). Accepts a sample name or a path."""
    if not os.path.isabs(path) and not os.path.isfile(path):
        candidate = os.path.join(SAMPLES_DIR, path if path.endswith(".json") else path + ".json")
        if os.path.isfile(candidate):
            path = candidate
    doc = json.load(open(path, encoding="utf-8"))
    if isinstance(doc, list):
        return doc, None, None
    if isinstance(doc, dict) and "signals" in doc:
        return doc["signals"], doc.get("key"), doc.get("now")
    raise tp.TrendError("invalid_signals_file", "signals file must be a list of signals or {signals: [...], key, now}: %s" % path)


def cmd_assess(args, with_trace=False):
    signals, key_embedded, now_embedded = _load_signals_file(args.signals)
    key = json.loads(args.key) if args.key else key_embedded
    now = args.now or now_embedded
    if key is None or now is None:
        print("not ok - assess needs --key and --now (or a sample carrying them)")
        return 1
    try:
        judgment = table.assess(key, signals, now, include_trace=with_trace)
    except tp.TrendError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        if args.json:
            print(json.dumps({"ok": False, "error": exc.as_dict()}, sort_keys=True, ensure_ascii=False))
        return 1
    if with_trace or args.command == "trace":
        out = table.trace(judgment)
    else:
        out = judgment
    if args.json:
        print(json.dumps(out, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        s = replay_mod.summarize(judgment)
        print("ok - trend style=%s audience=%s region=%s window=%s" % (
            judgment["key"]["style"], judgment["key"]["audience"], judgment["key"]["region"], judgment["key"]["window"]))
        print("ok - popularity_stage=%s(%s) rule=%s" % (
            s["popularity_stage"], s["popularity_stage_detail"].get("code"), s["popularity_stage_rule"]))
        print("ok - fatigue_risk=%s rule=%s" % (s["fatigue_risk"], s["fatigue_risk_rule"]))
        print("ok - growth_call=%s rule=%s" % (s["growth_call"], s["growth_call_rule"]))
        for d in tp.DIMENSIONS:
            c = judgment["dimensions"][d]
            print("ok - %s(%s) status=%s value=%s" % (
                d, c["zh"], c["status"], json.dumps(c["value"], ensure_ascii=False, sort_keys=True)[:140]))
        if with_trace or args.command == "trace":
            print("ok - trace cells=%d" % len(out["cells"]))
        print("judgment_digest=%s" % s["judgment_digest"])
    return 0


def cmd_replay(args):
    argv = []
    if args.glassmorphism or not args.liquid_glass:
        argv.append("--glassmorphism")
    if args.liquid_glass:
        argv.append("--liquid-glass")
    argv += ["--t02", args.t02, "--t05", args.t05, "--now", args.now]
    if args.json:
        argv.append("--json")
    return replay_mod.main(argv)


def cmd_protocol(args):
    try:
        protocol = tp.load_protocol(check=True)
    except tp.TrendError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1
    actual = tp.protocol_sha256()
    info = {
        "id": protocol.get("id"),
        "issue": protocol.get("issue"),
        "trend_protocol_sha256": protocol.get("trend_protocol_sha256"),
        "computed_sha256": actual,
        "ok": protocol.get("trend_protocol_sha256") == actual,
    }
    if args.check:
        print("ok - trend protocol sha256=%s" % actual)
        return 0 if info["ok"] else 1
    _emit(info, args.json)
    return 0


def build_parser():
    parser = argparse.ArgumentParser(prog="trend.py", description="Taste RSI T07 explainable trend judgment CLI")
    sub = parser.add_subparsers(dest="command")

    assess_p = sub.add_parser("assess", help="assess one trend key from a signals file")
    assess_p.add_argument("--key", default=None, help='JSON key object: {"style":...,"audience":...,"region":...,"window":"YYYY-YYYY"}')
    assess_p.add_argument("--signals", required=True, help="signals JSON file or sample name under samples/")
    assess_p.add_argument("--now", default=None, help="RFC 3339 instant")
    assess_p.add_argument("--json", action="store_true")
    assess_p.add_argument("--with-trace", action="store_true")

    trace_p = sub.add_parser("trace", help="print the trace chain key -> cell -> source -> record -> raw window")
    trace_p.add_argument("--key", default=None)
    trace_p.add_argument("--signals", required=True)
    trace_p.add_argument("--now", default=None)
    trace_p.add_argument("--json", action="store_true")

    replay_p = sub.add_parser("replay", help="offline glassmorphism replay from locked snapshots")
    replay_p.add_argument("--glassmorphism", action="store_true")
    replay_p.add_argument("--liquid-glass", action="store_true")
    replay_p.add_argument("--t02", default=replay_mod.DEFAULT_T02)
    replay_p.add_argument("--t05", default=replay_mod.DEFAULT_T05)
    replay_p.add_argument("--now", default=replay_mod.DEFAULT_NOW)
    replay_p.add_argument("--json", action="store_true")

    proto_p = sub.add_parser("protocol", help="print or check the frozen trend protocol sha256")
    proto_p.add_argument("--check", action="store_true")
    proto_p.add_argument("--json", action="store_true")
    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    if args.command == "assess":
        return cmd_assess(args)
    if args.command == "trace":
        args.command = "trace"
        return cmd_assess(args)
    if args.command == "replay":
        return cmd_replay(args)
    if args.command == "protocol":
        return cmd_protocol(args)
    parser.print_help()
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
