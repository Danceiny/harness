"""Compare restoring the same historical release after starting from an older branch."""

import sys

from score import read, root, verify, write


def evaluate(path):
    task, rep, arm = path.parent.name.split("-")
    r = read(path)
    calls = [read(p) for p in sorted(path.parent.glob("*.call"))]
    assert all(c["model"] == ["claude-haiku-4-5"] and not c["error"] for c in calls)
    assert len(calls) == len(r["events"]) + int(r["lookup"])
    assert (path.parent / "7.rs").exists()
    u = [c["usage"] for c in calls]
    tokens = lambda name: sum(i[name] for i in u)
    i = (
        tokens("input_tokens")
        + tokens("cache_read_input_tokens")
        + tokens("cache_creation_input_tokens")
    )
    o = tokens("output_tokens")
    return {
        "task": task,
        "rep": rep,
        "arm": arm,
        "lookup": int(r["lookup"]),
        "passed_old": int(not any(n < 7 for n in r["failed"])),
        "new": int(7 not in r["failed"]),
        "final": int(not r["failed"]),
        "accepted": int(r["accepted"]),
        "calls": len(calls),
        "gate": int(bool(r["events"][0]["gate"])),
        "input": i,
        "output": o,
        "tokens": i + o,
        "cost": sum(c["cost"] for c in calls),
        "fail": ",".join(map(str, sorted(set(r["failed"])))) or "-",
    }


if __name__ == "__main__":
    verify("supplement.sha256")
    rows = [evaluate(p) for p in sorted((root / "handoff").glob("*/score.json"))]
    if "--partial" not in sys.argv:
        assert len(rows) == 24
        write("handoff.csv", rows)
    for row in rows:
        print(
            row["task"],
            row["rep"],
            row["arm"],
            row["lookup"],
            row["fail"],
            row["tokens"],
        )
    for a in "ABCD":
        group = [r for r in rows if r["arm"] == a]
        print(
            a,
            len(group),
            {
                k: sum(r[k] for r in group)
                for k in (
                    "lookup",
                    "passed_old",
                    "new",
                    "final",
                    "gate",
                    "tokens",
                    "calls",
                    "cost",
                )
            },
        )
