"""Offline, paired evaluation of task plans. See README.md for the trial protocol."""
from collections import defaultdict
from hashlib import sha256
import json
import math
from pathlib import Path
import random
from statistics import mean
import sys

PUBLIC = Path(__file__).with_name("calibration.json")
HOSTS = ("codex", "claude")
ARMS = ["grok"] + [f"{h}.{a}" for h in HOSTS for a in ("current", "prompt", "full")]
METRICS = ("accuracy", "coverage", "handoff", "seconds")
COSTS = ("reviews", "false_alarms", "rework", "interruptions", "latency_seconds", "cost")
DRAWS = 20_000


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def nonempty(s):
    return isinstance(s, str) and bool(s.strip())


def finite(n):
    return type(n) in (int, float) and math.isfinite(n) and n >= 0


def normalized(s):
    return " ".join(s.casefold().split())


def freeze(plan):
    """Pin the analysis code and inputs before generating any output."""
    public = json.loads(PUBLIC.read_text(encoding="utf8"))
    held = plan["phase"] == "heldout"
    require(held or plan == public, "use the frozen calibration cases or independent heldout cases")
    keys = ["environment", "reference", "budget"] + (["pilot", "executor", *HOSTS] if held else [])
    for key in keys:
        require(nonempty(plan[key]), key)
    require(len(plan["commit"]) == 40 and all(c in "0123456789abcdef" for c in plan["commit"]), "commit")
    for key in ["readers", "repeats", "timeout_seconds"] + (["minimum_tasks"] if held else []):
        require(type(plan[key]) is int and plan[key] > 0, key)
    require(type(plan["seed"]) is int and type(plan["reference_retries"]) is int
            and plan["reference_retries"] >= 0, "seed/retry limit")

    cases = plan["cases"]
    require(cases, "empty trial")
    excluded = public["cases"] if held else []
    ids = {c["id"] for c in excluded}
    inputs = {normalized(c["input"]) for c in excluded}
    slots = []
    rng = random.Random(plan["seed"])
    for case in cases:
        for key in ("id", "stratum", "input", "answer", "change"):
            require(nonempty(case[key]), key)
        prompt = normalized(case["input"])
        require(case["id"] not in ids and prompt not in inputs, "public or duplicate case")
        ids.add(case["id"])
        inputs.add(prompt)
        if held:
            criteria, critical = case["criteria"], case["critical"]
            require(isinstance(criteria, list) and isinstance(critical, list) and criteria
                    and all(map(nonempty, criteria)) and len(set(criteria)) == len(criteria)
                    and set(critical) <= set(criteria), "freeze the rubric before scoring")
        for repeat in range(1, plan["repeats"] + 1):
            order = rng.sample(ARMS, len(ARMS))
            slots.extend({"id": case["id"], "repeat": repeat, "arm": arm} for arm in order)
    canon = json.dumps([plan, slots], sort_keys=True, allow_nan=False).encode()
    digest = sha256(Path(__file__).read_bytes() + PUBLIC.read_bytes() + canon).hexdigest()
    frozen = {"pin": digest, "slots": slots}
    if not held:
        frozen["observations"] = [dict(case, **plan["observation_defaults_per_case"]) for case in cases]
    return frozen


def sample(plan, case, row, readers):
    status = row["status"]
    limit = plan["timeout_seconds"]
    require(status in ("ok", "timeout", "no_output"), "invalid status")
    costs = [row["overhead"][k] for k in COSTS]
    require(all(map(finite, costs)), "missing or invalid cost")
    flags = row["vetoes"]
    require(isinstance(flags, list) and all(map(nonempty, flags)), "invalid veto list")
    if status != "ok":
        require(row["readers"] == [], "unavailable version has reader scores")
        return [0, 0, 0, limit], [], costs, bool(flags)
    require(len(row["readers"]) == plan["readers"], "wrong reader count")
    times = []
    for person, correct, seconds in row["readers"]:
        require(nonempty(person) and person not in readers, "reader saw the same task twice")
        readers.add(person)
        require(type(correct) is bool and finite(seconds) and 0 < seconds <= limit, "invalid reader response")
        if correct:
            times.append(seconds)
    n = plan["readers"]
    accuracy = len(times) / n
    seconds = (sum(times) + (n - len(times)) * limit) / n
    rubric = set(case.get("criteria", ["falsifier"]))
    hits = row["hits"]
    require(isinstance(hits, list) and set(hits) <= rubric, "unknown rubric item")
    veto = bool(flags or set(case.get("critical", [])) - set(hits))
    require(type(row["first"]) is bool and type(row["accepted"]) is bool, "invalid handoff")
    handoff = int(row["first"] and row["accepted"])
    return [accuracy, len(set(hits)) / len(rubric), handoff, seconds], times, costs, veto


def average(rows):
    return [mean(column) for column in zip(*rows)]


def compare(pairs, seed):
    # One draw selects whole tasks within each stratum, jointly for all metrics.
    rng = random.Random(seed)
    changes = [row for group in pairs.values() for row in group]
    n = len(changes)
    draws = [[] for _ in METRICS]
    for _ in range(DRAWS):
        draw = [rng.choice(group) for group in pairs.values() for _ in group]
        for dist, values in zip(draws, zip(*draw)):
            dist.append(sum(values) / n)
    result = {}
    for metric, delta, dist in zip(METRICS, average(changes), draws):
        dist.sort()
        result[metric] = {"mean": delta, "ci95": [dist[DRAWS // 40 - 1], dist[39 * DRAWS // 40 - 1]]}
    return result


def check_trace(plan, row, file):
    require(not file.is_symlink() and file.is_file(), "missing evidence")
    raw = file.read_bytes()
    trace = json.loads(raw)
    for key in ("id", "arm", "repeat", "attempt", "status"):
        require(row[key] == trace[key], f"mismatched evidence {key}")
    client = "reference" if row["arm"] == "grok" else row["arm"].split(".")[0]
    for key, setting in [("commit", "commit"), ("client", client), ("executor", "executor")]:
        require(nonempty(trace[key]) and trace[key] == plan.get(setting, trace[key]),
                f"mismatched {key}")
    fields = ["failure"]
    if row["status"] == "ok":
        fields = ["draft", "revision", "display", "acceptance"]
        if row["arm"].endswith(".full"):
            fields.append("review")
    for key in fields:
        require(nonempty(trace[key]), f"missing trace {key}")
    # Provenance is declared, not authenticated (a string cannot prove a live
    # run). Only traces that declare `live` count as evidence; a fixture, a
    # synthetic trace or a missing declaration never produces a pass.
    return sha256(raw).hexdigest(), trace.get("provenance") == "live"


def score(plan, rows, directory):
    frozen = freeze(plan)
    tasks = {c["id"]: c for c in plan["cases"]}
    slots = {(s["id"], s["repeat"], s["arm"]): [] for s in frozen["slots"]}
    seen, artifacts = defaultdict(set), {}
    for row in rows:
        task, repeat, arm = row["id"], row["repeat"], row["arm"]
        key = task, repeat, arm
        require(type(repeat) is int and key in slots, f"unregistered observation {key}")
        attempts = slots[key]
        require(type(row["attempt"]) is int and row["attempt"] == len(attempts) + 1,
                f"duplicate or unordered attempt {key}")
        if attempts:
            require(arm == "grok" and len(attempts) <= plan["reference_retries"]
                    and attempts[-1]["status"] != "ok", "unregistered retry")
        path = Path(row["evidence"])
        require(path.name == str(path) and not path.is_absolute(), "invalid evidence path")
        digest, live = check_trace(plan, row, directory / path)
        artifacts[str(path)] = digest
        row = dict(row, values=sample(plan, tasks[task], row, seen[task]), live=live)
        attempts.append(row)

    result = {"pin": frozen["pin"], "phase": plan["phase"], "traces": artifacts, "arms": {}}
    per_task, vetoes = {}, set()
    for arm in ARMS:
        values = defaultdict(list)
        times, costs, missing, nonlive = [], [], [], []
        for key, attempts in slots.items():
            task, repeat, name = key
            if arm != name:
                continue
            if not attempts or (arm == "grok" and attempts[-1]["status"] != "ok"):
                missing.append([task, repeat])
            if attempts and not attempts[-1]["live"]:
                nonlive.append([task, repeat])
            costs.extend(a["values"][2] for a in attempts)
            if attempts:
                metrics, correct, _, veto = attempts[-1]["values"]
                values[task].append(metrics)
                times.extend(correct)
                if veto:
                    vetoes.add(arm)
        summary = {"missing": missing, "nonlive": nonlive, "veto": arm in vetoes,
                   "attempts": len(costs),
                   "overhead": dict(zip(COSTS, map(sum, zip(*costs))))}
        if not missing:
            per_task[arm] = {t: average(v) for t, v in values.items()}
            summary.update(zip(METRICS, average(per_task[arm].values())))
            summary["correct_seconds"] = mean(times) if times else None
        result["arms"][arm] = summary

    for host in HOSTS:
        arm = host + ".full"
        out = result[host] = {"verdict": "insufficient", "reasons": []}
        if plan["phase"] == "calibration":
            out["verdict"] = "calibration"
            continue
        # Missing rows, a missing reference or fixture/unprovenanced traces are
        # insufficient evidence for this host and never a pass.
        reference = result["arms"]["grok"]
        candidate = result["arms"][arm]
        if "grok" not in per_task or reference["nonlive"]:
            out["reasons"].append("missing valid live Grok Build reference")
        if arm not in per_task or candidate["nonlive"]:
            out["reasons"].append("missing live candidate observations")
        if out["reasons"]:
            continue
        if arm in vetoes:
            out["verdict"] = "fail"
            out["reasons"].append("critical candidate error")
        elif len(tasks) >= plan["minimum_tasks"]:
            pairs = defaultdict(list)
            for task, case in tasks.items():
                delta = [a - b for a, b in zip(per_task[arm][task], per_task["grok"][task])]
                delta[-1] *= -1  # Shorter is better.
                pairs[case["stratum"]].append(delta)
            if min(map(len, pairs.values())) < 2:
                out["reasons"].append("fewer than two tasks per stratum")
                continue
            change = out["change"] = compare(pairs, plan["seed"])
            limits = [m["ci95"] for m in change.values()]
            if any(upper < 0 for lower, upper in limits):
                out["verdict"] = "fail"
                out["reasons"].append("negative upper bound")
            elif all(lower >= 0 for lower, upper in limits):
                tie = all(not any(d) for group in pairs.values() for d in group)
                out["verdict"] = "fixed_set_tie" if tie else "pass"
                if tie:
                    out["reasons"].append("exact tie on this fixed set")
            else:
                out["reasons"].append("interval crosses zero")
        else:
            out["reasons"].append("fewer tasks than minimum_tasks")
    result["live"] = plan["phase"] == "heldout" and all(
        not summary["missing"] and not summary["nonlive"] for summary in result["arms"].values()
    )
    result["expand"] = result["live"] and all(result[h]["verdict"] == "pass" for h in HOSTS)
    return result


def main(args):
    require((len(args) == 2 and args[0] == "freeze") or (len(args) == 4 and args[0] == "score"),
            "usage: evaluate.py freeze PROTOCOL | evaluate.py score PROTOCOL PIN ROWS.jsonl")
    plan = json.loads(Path(args[1]).read_text(encoding="utf8"))
    result = freeze(plan)
    if args[0] == "score":
        require(args[2] == result["pin"], "pin mismatch: protocol or scoring code changed")
        path = Path(args[3])
        with path.open(encoding="utf8") as lines:
            result = score(plan, map(json.loads, lines), path.parent)
    print(json.dumps(result, indent=2))
    return 0 if args[0] == "freeze" or result["expand"] else 2


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except (KeyError, ValueError, TypeError, OSError, OverflowError) as error:
        sys.exit(f"invalid trial: {error}")
