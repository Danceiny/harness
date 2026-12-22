"""Rebuild per-task and aggregate scores from immutable call and commit records."""

import collections
import csv
import hashlib
import json
import sys
from pathlib import Path

from cases import holdout

root = Path(__file__).resolve().parent


def read(path):
    return json.loads(path.read_text())


def verify(manifest):
    for line in (root / manifest).read_text().splitlines():
        h, name = line.split("  ", 1)
        assert hashlib.sha256((root / name).read_bytes()).hexdigest() == h, name


def evaluate(folder):
    task, rep, arm = folder.name.split("-")
    commits = [read(folder / f"{t}.json") for t in range(1, 7)]
    first = [set(row["fail"]) for row in commits]
    c = collections.Counter(retry_tokens=0)
    for i, r in enumerate(commits):
        t = i + 1
        prev = first[i - 1] if i else set(range(1, 7))
        c["steps"] += 1
        c["accepted"] += int(r["accepted"])
        c["new_pass"] += int(t not in first[i])
        c["all_pass"] += int(not any(k <= t for k in first[i]))
        c["gate_hits"] += int(bool(r["events"][0]["gate"]))
        c["gate_repaired"] += int(bool(r["events"][0]["gate"]) and r["accepted"])
        c["compile_or_format_retry"] += int(bool(r["events"][0]["error"]))
        c["broken_old"] += int(bool((first[i] - prev) & set(range(t))))
        assert len(r["events"]) in (1, 2)
        for k, event in enumerate(r["events"]):
            d = read(folder / f"{t}.{k}.call")
            assert not d["error"] and d["model"] == ["claude-haiku-4-5"]
            assert not event["gate"] or arm == "D"
            c["calls"] += 1
            c["ms"] += d["ms"]
            c["estimated_usd"] += d["cost"]
            for a, b in [
                ("input", "input_tokens"),
                ("output", "output_tokens"),
                ("read", "cache_read_input_tokens"),
                ("write", "cache_creation_input_tokens"),
            ]:
                c[a] += d["usage"][b]
                c["tokens"] += d["usage"][b]
                if k:
                    c["retry_tokens"] += d["usage"][b]
        if not r["accepted"]:
            old = folder / f"{i}.rs" if i else root / "src" / (task + ".rs")
            assert old.read_bytes() == (folder / f"{t}.rs").read_bytes()
        else:
            assert r["fail"] == r["events"][-1]["hidden"]
    assert len(list(folder.glob("*.call"))) == c["calls"]
    c["eligible"] = 5
    c["initial"] = 0
    c["retained"] = 0
    for t in range(1, 6):
        if t not in first[t - 1]:
            c["initial"] += 1
            c["retained"] += int(all(t not in s for s in first[t:]))
    c["anchor"] = int(all(1 not in row for row in first))
    c["final"] = int(not first[-1])
    c["n"] = 1
    c["final_checks"] = len(holdout(task)) - len(commits[-1]["fail"])
    c["checks"] = len(holdout(task))
    c["no_retry_final"] = int(not first[-1] and len(commits[-1]["events"]) == 1)
    summary = " / ".join(
        ",".join(map(str, sorted(s & set(range(i + 2))))) or "-"
        for i, s in enumerate(first)
    )
    return dict(task=task, rep=rep, arm=arm, active_failures=summary, **c)


def write(name, rows):
    with (root / name).open("w", encoding="utf-8-sig", newline="") as f:
        w = csv.DictWriter(f, fieldnames=rows[0].keys())
        w.writeheader()
        w.writerows(rows)


def aggregate(rows, arm):
    group = [r for r in rows if r["arm"] == arm]
    return {
        k: sum(r[k] for r in group)
        for k in group[0]
        if k not in ("task", "rep", "arm", "active_failures")
    }


if __name__ == "__main__":
    verify("freeze.sha256")
    if (root / "sealed.sha256").exists():
        verify("sealed.sha256")
    partial = "--partial" in sys.argv
    rows = [
        evaluate(f)
        for f in sorted((root / "logs").iterdir())
        if (f / "6.json").exists()
    ]
    for r in rows:
        print(
            r["task"],
            r["rep"],
            r["arm"],
            r["retained"],
            r["initial"],
            r["final"],
            r["tokens"],
            r["active_failures"],
        )
    if not partial:
        assert len(rows) == 24
        totals = [dict(arm=a, **aggregate(rows, a)) for a in "ABCD"]
        write("runs.csv", rows)
        write("totals.csv", totals)
        for s in totals:
            print(s)
        for a, b in ["AB", "BC", "CD", "AD"]:
            for field in ["final", "retained", "tokens"]:
                v = [r[field] for r in rows if r["arm"] == a]
                w = [r[field] for r in rows if r["arm"] == b]
                print(
                    a,
                    b,
                    field,
                    "later higher/equal/lower",
                    sum(j > i for i, j in zip(v, w)),
                    sum(j == i for i, j in zip(v, w)),
                    sum(j < i for i, j in zip(v, w)),
                )
        print(
            "missing-usage requests:",
            len(list((root / "logs").glob("*/*.transport"))),
            "provider errors:",
            len(list((root / "logs").glob("*/*.error"))),
        )
