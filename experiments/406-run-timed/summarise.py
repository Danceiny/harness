#!/usr/bin/env python3
"""Summarise the run_timed phase probe (issue #406): where the overshoot goes, and what the candidate recovers.

    python3 summarise.py results/rows.csv

No network, no harness home, no model call.
"""
import csv
import sys
from collections import defaultdict

# A strict partition of the wall clock. `late_us` is deliberately not in it: in the candidate the deadline
# is taken before the spawn, so lateness overlaps the spawn and summing the two would double-count it.
PARTS = ["spawn_only_us", "threads_us", "wait_us", "kill_us", "reap_us", "join_us"]
LABEL = {"spawn_only_us": "spawn", "threads_us": "drain-threads", "wait_us": "wait",
         "kill_us": "kill", "reap_us": "reap", "join_us": "join"}


def pct(values, p):
    if not values:
        return 0
    values = sorted(values)
    k = (len(values) - 1) * p / 100
    lo, hi = int(k), min(int(k) + 1, len(values) - 1)
    return values[lo] + (values[hi] - values[lo]) * (k - lo)


def ms(us):
    return f"{us / 1000:.1f}"


def load(path):
    groups = defaultdict(list)
    with open(path, newline="") as handle:
        for row in csv.DictReader(handle):
            key = (row["arm"], row["child"], int(row["budget_ms"]), int(row["threads"]),
                   row["outcome"], row["variant"])
            groups[key].append({k: int(v) for k, v in row.items() if k.endswith("_us")})
    return groups


def main(path):
    groups = load(path)

    print("=" * 110)
    print("1. A killed child's total, decomposed. total == spawn + drain-threads + wait + kill + reap + join")
    print("   (`wait` is time in the poll loop and so contains the budget itself; `late` below is how far")
    print("    past the deadline the decision to kill was taken.)")
    print("=" * 110)
    for key in sorted(groups):
        arm, child, budget, par, outcome, variant = key
        if outcome != "timed-out":
            continue
        rows = groups[key]
        n = len(rows)
        over = sum(r["overshoot_us"] for r in rows) / n
        parts = {c: sum(r[c] for r in rows) / n for c in PARTS}
        # What the budget does not pay for: everything outside the poll loop, plus how late the loop was.
        outside = sum(parts[c] for c in PARTS if c != "wait_us") + sum(r["late_us"] for r in rows) / n
        print(f"  {arm:<6} {variant:<5} child={child:<5} budget={budget:>5}ms par={par:<3} n={n:<5} "
              f"mean overshoot {ms(over):>7} ms; outside the budget {ms(outside):>7} ms = "
              + " + ".join(f"{LABEL[c]} {ms(parts[c])}" for c in PARTS if c != "wait_us")
              + f" + late {ms(sum(r['late_us'] for r in rows) / n)}")

    print()
    print("=" * 110)
    print("2. Totals and the worst case seen, per arm (ms: median / p90 / p99 / max)")
    print("=" * 110)
    cols = ["total_us", "overshoot_us", "spawn_only_us", "late_us", "join_us", "teardown_us"]
    print(f"{'arm':<6} {'variant':<6} {'child':<6} {'budget':>7} {'par':>4} {'outcome':<10} {'n':>5}  "
          + "  ".join(f"{c[:-3]:>25}" for c in cols))
    for key in sorted(groups):
        arm, child, budget, par, outcome, variant = key
        rows = groups[key]
        cells = [f"{ms(pct([r[c] for r in rows],50)):>6} {ms(pct([r[c] for r in rows],90)):>6} "
                 f"{ms(pct([r[c] for r in rows],99)):>5} {ms(max(r[c] for r in rows)):>6}" for c in cols]
        print(f"{arm:<6} {variant:<6} {child:<6} {budget:>6}ms {par:>4} {outcome:<10} {len(rows):>5}  "
              + "  ".join(cells))

    print()
    print("=" * 110)
    print("3. As-is against the candidate, same arm, same load")
    print("=" * 110)
    seen = set()
    for arm, child, budget, par, outcome, _ in sorted(groups):
        shape = (arm, child, budget, par, outcome)
        if shape in seen:
            continue
        seen.add(shape)
        a = groups.get((arm, child, budget, par, outcome, "as-is"), [])
        f = groups.get((arm, child, budget, par, outcome, "fixed"), [])
        if not a or not f:
            print(f"  {arm:<6} child={child:<5} budget={budget:>5}ms par={par:<3} {outcome:<10} "
                  f"— only one variant reached this outcome (as-is n={len(a)}, candidate n={len(f)})")
            continue
        ao = [r["overshoot_us"] for r in a]
        fo = [r["overshoot_us"] for r in f]
        print(f"  {arm:<6} child={child:<5} budget={budget:>5}ms par={par:<3} {outcome:<10} "
              f"overshoot median {ms(pct(ao,50)):>7} -> {ms(pct(fo,50)):>7} ms   "
              f"p99 {ms(pct(ao,99)):>7} -> {ms(pct(fo,99)):>7}   "
              f"max {ms(max(ao)):>7} -> {ms(max(fo)):>7}   (n {len(a)} / {len(f)})")

    print()
    print("=" * 110)
    print("4. How often a call ran past the time it was given")
    print("=" * 110)
    tally = defaultdict(lambda: [0, 0])
    for (arm, child, budget, par, _, variant), rows in groups.items():
        t = tally[(arm, child, budget, par, variant)]
        t[1] += len(rows)
        t[0] += sum(1 for r in rows if r["overshoot_us"] > 0)
    for key in sorted(tally):
        over, n = tally[key]
        arm, child, budget, par, variant = key
        print(f"  {arm:<6} {variant:<5} child={child:<5} budget={budget:>5}ms par={par:<3} "
              f"{over} of {n} ({100 * over / n:.1f}%) overshot")


def aggregate(path, out):
    """Per-arm aggregates: every figure quoted in README.md and the changelog comes from these."""
    groups = load(path)
    fields = PARTS + ["total_us", "overshoot_us", "late_us", "teardown_us"]
    with open(out, "w", newline="") as handle:
        writer = csv.writer(handle)
        writer.writerow(["arm", "variant", "child", "budget_ms", "threads", "outcome", "n"]
                        + [f"{f[:-3]}_{s}_us" for f in fields for s in ("mean", "p50", "p90", "p99", "max")])
        for key in sorted(groups):
            arm, child, budget, par, outcome, variant = key
            rows = groups[key]
            cells = []
            for f in fields:
                vals = [r[f] for r in rows]
                cells += [round(sum(vals) / len(vals)), round(pct(vals, 50)), round(pct(vals, 90)),
                          round(pct(vals, 99)), max(vals)]
            writer.writerow([arm, variant, child, budget, par, outcome, len(rows)] + cells)


if __name__ == "__main__":
    if len(sys.argv) > 2 and sys.argv[1] == "--csv":
        aggregate(sys.argv[2], sys.argv[3] if len(sys.argv) > 3 else "results/by-arm.csv")
    else:
        main(sys.argv[1] if len(sys.argv) > 1 else "results/rows.csv")
