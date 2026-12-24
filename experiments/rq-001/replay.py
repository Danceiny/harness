"""Recompute a snapshot from anonymous observations, without any provider access."""

import csv
import itertools
import re
from collections import defaultdict
from pathlib import Path

from policy import ARMS

ROOT = Path(__file__).resolve().parent
MODELS = ("claude-haiku-5.5", "glm-5.4", "deepseek-v4.1-flash-1214",
          "deepseek-v4-pro", "kimi-k2.7-code")
BUDGETS = (20, 50, 100)
STOPS = {"success": "end_turn", "stopped": "max_tokens", "error_max_turns": "tool_use"}
EXPECTED = {f"H{i:02}-{r}{a}" for i in range(1, 21) for r in range(2) for a in ARMS}


def read(name):
    with (ROOT / name).open(encoding="utf-8", newline="") as data:
        return list(csv.DictReader(data))


def check(condition, message):
    if not condition:
        raise ValueError(message)


def usage(row):
    tokens = int(row["tokens"])
    check(0 <= int(row["uncached"]) <= tokens and tokens > 0, "invalid usage")
    return tokens


def calibration(rows):
    cells = set(itertools.product(("C1", "C2", "C3"), MODELS, BUDGETS))
    for row in rows:
        budget = int(row["budget"])
        key = row["case"], row["model"], budget
        check(key in cells, f"unexpected or duplicate cell {key}")
        cells.remove(key)
        check(0 < int(row["rounds"]) <= budget and row["green"] in ("0", "1"), key)
        check(STOPS.get(row["end"]) == row["stop_reason"], key)
        if row["end"] == "error_max_turns":
            check(int(row["rounds"]) == budget, key)
        usage(row)
    check(not cells, "incomplete calibration")
    return {b: [x for x in rows if int(x["budget"]) == b] for b in BUDGETS}


def validate(chains, attempts, final=False):
    remaining = EXPECTED.copy()
    logs = defaultdict(dict)
    for row in attempts:
        key, stage = row["chain"], row["stage"]
        check(key in EXPECTED and row["model"] == "glm-5.4", key)
        check(re.fullmatch("[012]_[01]", stage) and stage not in logs[key], key)
        check(stage.endswith("0") or key[-1] in "DEF", key)
        check(row["status"] in STOPS and 0 < int(row["reported"]) <= 100, key)
        if row["status"] == "error_max_turns":
            check(int(row["reported"]) == 100, key)
        usage(row)
        logs[key][stage] = row
    for row in chains:
        key = row["chain"]
        check(key in remaining, f"unexpected or duplicate chain {key}")
        remaining.remove(key)
        check(re.fullmatch("[01]{3}", row["trace"]), key)
        check(row["production"] in ("0", "1"), key)
        check(row["strict"] == "0" or (row["strict"] == "1" and solved(row)), key)
        check(0 <= int(row["rollback"]) <= (3 if key.endswith("F") else 0), key)
        group = logs.pop(key, {})
        check({"0_0", "1_0", "2_0"} <= group.keys(), f"missing stage {key}")
        for field in ("tokens", "uncached"):
            check(sum(int(x[field]) for x in group.values()) == int(row[field]), key)
    check(not logs, "attempt without complete chain")
    check(not final or not remaining, f"missing {len(remaining)} chains")


def solved(row):
    return row["trace"][-1] == "1" and row["production"] == "1"


def metrics(rows):
    initial = sum(x["trace"][0] == "1" for x in rows)
    kept = sum(x["trace"] == "111" for x in rows)
    wins = sum(map(solved, rows))
    cost = sum(map(usage, rows))
    return len(rows), kept, initial, wins, cost, round(cost / wins) if wins else None


def main(final=False):
    groups = calibration(read("calibration.csv"))
    print("budget / turn cap / output cap / natural / green / tokens")
    for b, rows in groups.items():
        print(b, *(sum(x["end"] == s for x in rows)
                   for s in ("error_max_turns", "stopped", "success")),
              sum(int(x["green"]) for x in rows), sum(map(usage, rows)))
    chains, attempts = read("chains.csv"), read("attempts.csv")
    validate(chains, attempts, final)
    print("Complete" if len(chains) == len(EXPECTED) else "Interim",
          len(chains), "/", len(EXPECTED), "chains,", len(attempts), "attempts")
    print("group / completed / kept / initial / solved / tokens / tokens per solution")
    print("all", *metrics(chains))
    for arm in ARMS:
        print(arm, *metrics([r for r in chains if r["chain"].endswith(arm)]))


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser()
    parser.add_argument("--final", action="store_true", help="require the full paired matrix")
    main(parser.parse_args().final)
