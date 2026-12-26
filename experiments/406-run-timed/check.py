#!/usr/bin/env python3
"""Hold README.md and the #406 changelog entry to `results/by-arm.csv`.

Every figure those two quote is asserted here against the aggregates, so a number cannot drift out of the
prose without this failing. Reads one committed CSV; no network, no harness home, no model call.

    python3 check.py
"""
import csv
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def arms(path):
    rows = {}
    for row in csv.DictReader(open(path, newline="")):
        key = (row["arm"], row["variant"], row["child"], int(row["budget_ms"]), row["outcome"])
        rows[key] = {k: (int(v) if k != "n" else int(v)) for k, v in row.items()
                     if k.endswith("_us") or k == "n"}
    return rows


def main():
    rows = arms(HERE / "results" / "by-arm.csv")
    bad = []

    def want(label, got, expected, tolerance=0.05):
        if expected == 0:
            ok = abs(got) <= 50  # microseconds: "0.0 ms" to the precision the prose quotes
        else:
            ok = abs(got - expected) <= abs(expected) * tolerance
        if not ok:
            bad.append(f"{label}: by-arm.csv says {got} us, the prose says {expected} us")

    # The headline arm: a hung child given 0 ms, under the issue's own load.
    head = rows[("loaded", "as-is", "hang", 0, "timed-out")]
    if head["n"] != 1600:
        bad.append(f"headline arm n: {head['n']}, the prose says 1600")
    want("headline overshoot mean", head["overshoot_mean_us"], 386_800)
    want("headline join mean", head["join_mean_us"], 256_300)
    want("headline start mean", head["spawn_only_mean_us"] + head["threads_mean_us"], 121_300)
    want("headline reap mean", head["reap_mean_us"], 9_200)
    want("headline poll lateness mean", head["late_mean_us"], 0)
    share = 100 * head["join_mean_us"] / head["overshoot_mean_us"]
    if not 60 <= share <= 70:
        bad.append(f"join share of the headline overshoot: {share:.0f}%, the prose says 66%")

    # The bound on the cause the issue describes at most length.
    late = [v["late_max_us"] for (arm, variant, _, _, outcome), v in rows.items()
            if arm == "loaded" and variant == "as-is" and outcome == "timed-out"]
    if round(max(late) / 1000, 1) != 19.6:
        bad.append(f"worst poll lateness under load: {max(late) / 1000:.1f} ms, the prose says 19.6 ms")

    # What the change recovered, and what charging the spawn would have cost.
    hung = lambda variant, field: [v[field] for (arm, var, child, _, outcome), v in rows.items()
                                   if arm == "loaded" and var == variant and child == "hang"
                                   and outcome == "timed-out"]
    for variant, median in (("as-is", 109_000), ("kept", 14_200), ("fixed", 11_900)):
        pooled = hung(variant, "overshoot_p50_us")
        if not pooled:
            bad.append(f"no loaded hung-child arm for {variant}")
        want(f"{variant} median overshoot is in range", min(pooled) <= median <= max(pooled), True, 0)
    for budget, expected in ((47, (194, 177, 565)), (300, (6, 2, 17)), (3000, (0, 0, 0))):
        got = tuple(rows.get(("loaded", v, "git", budget, "timed-out"), {"n": 0})["n"]
                    for v in ("as-is", "kept", "fixed"))
        if got != expected:
            bad.append(f"git cut off on a {budget} ms budget: {got}, the prose says {expected}")

    if bad:
        print("check.py: README.md and the changelog disagree with results/by-arm.csv:")
        for line in bad:
            print(f"  - {line}")
        return 1
    print(f"check.py: every figure README.md and the #406 changelog entry quote matches "
          f"results/by-arm.csv ({len(rows)} arms).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
