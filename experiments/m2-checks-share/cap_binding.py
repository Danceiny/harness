#!/usr/bin/env python3
"""Where `CHECKS_SHARE` is the term that actually binds the further-check budget.

`clock::checks_cap` is

    cap = min(limits.checks, CHECKS_SHARE% * (time_left + already_spent))

so the share is only the operative term while it is below the mode's own ceiling.
This script reads `CHECKS_SHARE`, the per-mode `checks` ceilings and the mode
bounds straight out of `rust/src/clock.rs`, so the answer follows the code rather
than a reading of it, and prints for each mode the crossover and the share of the
mode's own range of time-left on which `CHECKS_SHARE` binds.

Offline: the standard library only. No model is called.

    python3 cap_binding.py [--unit-cost-minutes 6.6]
"""

import argparse
import re
import sys
from pathlib import Path

SRC = Path(__file__).resolve().parents[2] / "rust" / "src" / "clock.rs"


def read_source(src: Path) -> tuple[int, dict[str, int], dict[str, int]]:
    text = src.read_text()

    share = re.search(r"pub const CHECKS_SHARE: i32 = (\d+);", text)
    if not share:
        sys.exit(f"{src}: CHECKS_SHARE not found")

    # `Mode::Blitz => (3, 0, 15),` -- lanes, wait, checks (minutes).
    checks = {
        m.group(1): _arith(m.group(2))
        for m in re.finditer(r"Mode::(\w+) => \(\s*\d+,\s*[^,]+,\s*([^)]+)\)", text)
    }
    if not checks:
        sys.exit(f"{src}: the limits table was not found")

    # `(Mode::Blitz, 3600),` -- upper bound of the mode in seconds of time left.
    bounds = {
        m.group(1): _arith(m.group(2)) // 60
        for m in re.finditer(r"\(Mode::(\w+), ([^)]+)\)", text)
    }
    return int(share.group(1)), checks, bounds


def _arith(expr: str) -> int:
    """`3 * 60` and `15` only: digits, `*` and spaces."""
    expr = expr.strip()
    if not re.fullmatch(r"[\d\s*]+", expr):
        sys.exit(f"unexpected number in clock.rs: {expr!r}")
    total = 1
    for piece in expr.split("*"):
        total *= int(piece.strip())
    return total


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument(
        "--unit-cost-minutes",
        type=float,
        default=None,
        help="cost of one real further check, to say whether the cap admits even one",
    )
    ap.add_argument("--source", type=Path, default=SRC)
    args = ap.parse_args()

    share, checks, bounds = read_source(args.source)
    print(f"source {args.source}")
    print(f"CHECKS_SHARE = {share}%\n")

    # The range of time-left that falls in each mode: the bound above it, to its own bound.
    ladder = ["Overdue", "Blitz", "Sprint", "Standard", "Deep", "Open"]
    lower = {"Blitz": 0, "Sprint": bounds.get("Blitz"), "Standard": bounds.get("Sprint"), "Deep": bounds.get("Standard")}

    head = f"{'mode':<10}{'time left':<18}{'ceiling':>9}{'crossover':>11}{'share binds':>13}"
    print(head)
    print("-" * len(head))
    for mode in ladder:
        ceiling = checks.get(mode)
        if ceiling is None:
            continue
        if mode == "Open":
            print(f"{mode:<10}{'no deadline':<18}{ceiling:>7}m{'n/a':>11}{'never':>13}"
                  "   (remaining is None: the ceiling is the cap)")
            continue
        if mode == "Overdue":
            print(f"{mode:<10}{'past due':<18}{ceiling:>7}m{'n/a':>11}{'n/a':>13}"
                  "   (the ceiling is 0: no further check runs)")
            continue
        low, high = lower[mode], bounds.get(mode)
        crossover = ceiling * 100 / share  # where share% * left == ceiling
        span = f"{low}-{high}m" if high else f">{low}m"
        if high:
            binding = max(0.0, min(high, crossover) - low) / (high - low)
            binds = f"{binding:.0%}"
        else:
            binds = "~0%"  # unbounded above, the ceiling wins past the crossover
        print(f"{mode:<10}{span:<18}{ceiling:>7}m{crossover:>10.0f}m{binds:>13}")

    print(
        "\n'share binds' is the fraction of the mode's own range of time-left on which\n"
        f"{share}% of the time left is below the mode's ceiling, and so sets the cap."
    )

    if args.unit_cost_minutes:
        cost = args.unit_cost_minutes
        print(f"\nWith one real further check costing {cost:g} minutes, the cap admits one only while")
        print(f"  {share}% * time_left >= {cost:g}m, i.e. time_left >= {cost * 100 / share:.0f}m.")
        for mode in ("Blitz", "Sprint", "Standard"):
            high = bounds.get(mode)
            low = lower[mode]
            if high is None:
                continue
            need = cost * 100 / share
            if need >= high:
                verdict = "never in this mode"
            elif need <= low:
                verdict = "always in this mode"
            else:
                verdict = f"only above {need:.0f}m left ({(high - need) / (high - low):.0%} of the mode)"
            print(f"  {mode:<9} {verdict}")


if __name__ == "__main__":
    main()
