#!/usr/bin/env python3
"""The cost of this repository's gate, from the log `scripts/rust-test.sh` writes.

Each part prints `ok <name> (<n>s)`, so one `make verify` log gives the whole
per-part distribution: how long the gate takes in CPU-seconds, how that is spread
over parts, and what the longest part costs. The wall-clock figure comes from
`time make verify` and is passed in, because the parts run `-P jobs` at a time.

Offline: the standard library only. No model is called.

    python3 gate_cost.py verify-run1.log --wall-seconds 396
"""

import argparse
import json
import re
import statistics
import sys
from pathlib import Path

LINE = re.compile(r"^(ok|FAILED)\s+(\S+)\s+\((\d+)s\)\s*$")


def parts_of(log: str) -> list[tuple[str, str, int]]:
    out = []
    for line in log.splitlines():
        found = LINE.match(line.strip())
        if found:
            out.append((found.group(1), found.group(2), int(found.group(3))))
    return out


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("log", type=Path)
    ap.add_argument("--wall-seconds", type=float, default=None)
    ap.add_argument("--json", type=Path, default=None)
    ap.add_argument("--top", type=int, default=10)
    args = ap.parse_args()

    parts = parts_of(args.log.read_text(errors="replace"))
    if not parts:
        sys.exit(f"{args.log}: no `ok <name> (<n>s)` line; is this a rust-test log?")

    seconds = [s for _, _, s in parts]
    total = sum(seconds)
    failed = [name for status, name, _ in parts if status == "FAILED"]
    ranked = sorted(parts, key=lambda p: -p[2])

    print(f"log {args.log}")
    print(f"parts: {len(parts)}, {len(failed)} failed")
    print(f"CPU-seconds over all parts: {total}s ({total / 60:.1f} min)")
    if args.wall_seconds:
        print(f"wall clock: {args.wall_seconds:.0f}s ({args.wall_seconds / 60:.2f} min)"
              f"  -- parallel speedup {total / args.wall_seconds:.1f}x")
    print(f"per part: median {statistics.median(seconds):.0f}s, mean {statistics.mean(seconds):.1f}s, "
          f"max {max(seconds)}s")
    zero = sum(1 for s in seconds if s == 0)
    print(f"parts under 1s: {zero} of {len(parts)} ({zero / len(parts):.0%})")

    # What it costs to run the gate at all: the longest part is the floor on wall clock.
    print(f"\nfloor on wall clock (the longest part alone): {max(seconds)}s ({max(seconds) / 60:.2f} min)")

    print(f"\nthe {args.top} longest parts:")
    for status, name, secs in ranked[: args.top]:
        print(f"  {name:<22}{secs:>5}s  {secs / total:>6.1%} of CPU-seconds"
              f"{'   FAILED' if status == 'FAILED' else ''}")

    if args.json:
        args.json.write_text(
            json.dumps(
                {
                    "log": str(args.log),
                    "parts": len(parts),
                    "failed": failed,
                    "cpu_seconds": total,
                    "wall_seconds": args.wall_seconds,
                    "median_s": statistics.median(seconds),
                    "mean_s": round(statistics.mean(seconds), 2),
                    "max_s": max(seconds),
                    "longest": [{"part": n, "seconds": s} for _, n, s in ranked],
                },
                indent=2,
            )
            + "\n"
        )
        print(f"\nwrote {args.json}")


if __name__ == "__main__":
    main()
