#!/usr/bin/env python3
"""Taste RSI T04 (#144): template supply, downloads and new-product samples, tracked SEPARATELY.

  ON-LINE (one snapshot fetch; polite; installs nothing):
    python3 -B experiments/taste/supply/supply.py fetch \
        --registry experiments/taste/supply/sources.json \
        --out experiments/taste/supply/snapshots/2026-12-24 [--previous DIR] [--state-dir DIR] [--now ISO]

  OFF-LINE (zero network):
    python3 -B experiments/taste/supply/supply.py replay --snapshot <dir> [--previous <dir>]
    python3 -B experiments/taste/supply/supply.py diff --a <dir> --b <dir> [--out <file>]
    python3 -B experiments/taste/supply/supply.py table --snapshot <dir>

Three tracks, never summed: supply (npm search + WordPress themes verified samples, with
search_total and coverage), downloads (npm per-package windows; overlapping windows are refused,
never summed), new_products (Product Hunt Atom feed rolling window; keyword match makes a
candidate, appearance in the feed never means adoption).

Standard library only; Python 3.9 compatible.
"""
from __future__ import annotations

import argparse
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)
from supply_lib.common import SupplyError, read_json, portable_path  # noqa: E402
from supply_lib import registry as registry_mod  # noqa: E402
from supply_lib import tables as tables_mod  # noqa: E402
from supply_lib import replay as replay_mod  # noqa: E402


def _dump(doc):
    return json.dumps(doc, indent=2, sort_keys=True, ensure_ascii=False)


def _pairs(text):
    """--param key=value (repeatable) -> dict; used to override registry fields for a degraded run."""
    out = {}
    for item in text or []:
        if "=" not in item:
            raise SupplyError("usage", "--param expects key=value, got %r" % item)
        key, value = item.split("=", 1)
        out[key] = value
    return out


def cmd_fetch(args):
    from supply_lib import fetch as fetch_mod  # imported only on the online path
    overrides = _pairs(getattr(args, "disable", None))
    for sid in overrides:
        if overrides[sid] != "true":
            raise SupplyError("usage", "--disable expects a source id, got %r" % sid)
    report = fetch_mod.run_fetch(
        registry_path=args.registry, out_dir=args.out, state_dir=args.state_dir,
        previous_dir=args.previous, now=args.now, fetcher=None, max_requests=args.max_requests,
        period=args.period, disable=set(overrides) if overrides else None)
    print(_dump(report))
    return 0


def cmd_replay(args):
    report = replay_mod.replay_snapshot(args.snapshot, previous_dir=args.previous)
    print(_dump(report))
    return 0 if not report["integrity"] else 1


def cmd_diff(args):
    changes = tables_mod.diff_snapshots(args.a, args.b)
    if args.out:
        from supply_lib.common import atomic_write_json
        atomic_write_json(args.out, changes)
        md_path = args.out[:-5] + ".md" if args.out.endswith(".json") else args.out + ".md"
        with open(md_path, "w", encoding="utf-8") as handle:
            handle.write(tables_mod.render_markdown(changes))
    print(_dump(changes))
    return 0


def cmd_table(args):
    table = read_json(os.path.join(args.snapshot, "table.json"))
    if not isinstance(table, dict) or table.get("schema") != tables_mod.TABLE_SCHEMA:
        raise SupplyError("invalid_snapshot", "no valid table.json in %s" % args.snapshot)
    print(_dump(table))
    return 0


def build_parser():
    parser = argparse.ArgumentParser(
        prog="supply.py",
        description="Taste RSI T04 (#144): supply, downloads and new-product samples tracked separately")
    sub = parser.add_subparsers(dest="command")

    p_fetch = sub.add_parser("fetch", help="ONLINE: fetch one snapshot (never a daemon; installs nothing)")
    p_fetch.add_argument("--registry", required=True)
    p_fetch.add_argument("--out", required=True)
    p_fetch.add_argument("--state-dir", default=None, help="optional: persist 403-disabled sources across runs")
    p_fetch.add_argument("--previous", default=None, help="optional previous snapshot dir: writes changes.json/.md")
    p_fetch.add_argument("--now", default=None, help="RFC 3339 instant (default: real UTC clock)")
    p_fetch.add_argument("--max-requests", type=int, default=None, help="global per-run request cap")
    p_fetch.add_argument("--period", default=None, help="period label (default: basename of --out)")
    p_fetch.add_argument("--disable", action="append", default=None, metavar="SOURCE=true",
                         help="skip a configured source for this run (degraded run; repeatable)")
    p_fetch.set_defaults(func=cmd_fetch)

    p_replay = sub.add_parser("replay", help="OFFLINE: verify a committed snapshot and recompute the table")
    p_replay.add_argument("--snapshot", required=True)
    p_replay.add_argument("--previous", default=None)
    p_replay.set_defaults(func=cmd_replay)

    p_diff = sub.add_parser("diff", help="OFFLINE: two-period change table between two snapshots")
    p_diff.add_argument("--a", required=True)
    p_diff.add_argument("--b", required=True)
    p_diff.add_argument("--out", default=None, help="write changes.json (and .md) here")
    p_diff.set_defaults(func=cmd_diff)

    p_table = sub.add_parser("table", help="OFFLINE: print the committed table.json of a snapshot")
    p_table.add_argument("--snapshot", required=True)
    p_table.set_defaults(func=cmd_table)

    p_reenable = sub.add_parser("reenable", help="human re-enable of a source disabled by 403")
    p_reenable.add_argument("--state-dir", required=True)
    p_reenable.add_argument("--source", required=True)
    p_reenable.add_argument("--now", default=None)

    def _reenable(args_):
        from supply_lib import fetch as fetch_mod
        from supply_lib.common import now_fn
        print(_dump(fetch_mod.reenable_source(args_.state_dir, args_.source, now_fn(args_.now)())))
        return 0
    p_reenable.set_defaults(func=_reenable)
    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    if not getattr(args, "func", None):
        parser.print_help()
        return 2
    try:
        return args.func(args)
    except SupplyError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message), file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
