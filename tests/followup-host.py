#!/usr/bin/env python3
"""Check host observations offline. See docs/followup-hosts.md for the trace contract."""
import argparse
import json
import sys
from collections import Counter, defaultdict

LIMIT = {"L1": 2000, "L2": 3000, "L3": 5000, "dynamic": 3000}
KINDS = ["initial", *LIMIT]


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def strings(row, *names):
    for name in names:
        require(isinstance(row.get(name), str) and row[name].strip(), f"missing {name}")


def number(row, name):
    value = row.get(name)
    require(type(value) is int and value >= 0, f"invalid {name}")
    return value


def p95(values):
    return sorted(values)[(95 * len(values) - 1) // 100]


def scenario(events):
    """Two sessions observed through restart, including the negative observation in B."""
    names = ("submit", "snapshot", "ended", "ask_second", "explain", "switch",
             "stored", "accepted", "displayed", "restart", "replay", "audit")
    require([e.get("event") for e in events] == list(names), "missing, extra or unordered event")
    stamp = [number(e, "ms") for e in events]
    require(stamp == sorted(stamp), "clock reversed")
    for e in events:
        strings(e, "ref")
    q, view, end, second, explanation, switch, saved, accepted, shown, restart, replay, audit = events
    strings(q, "session", "question")
    strings(second, "question")
    strings(switch, "session")
    strings(saved, "version")
    strings(shown, "message")
    strings(explanation, "evidence")
    require(q["session"] != switch["session"], "need two sessions")
    require(second["question"] != q["question"], "need a separate follow-up")
    for e in (view, end, second, explanation, saved, accepted, shown, replay, audit):
        require(e.get("session") == q["session"], "wrong session")
        expected = second if e in (second, explanation) else q
        require(e.get("question") == expected["question"], "wrong question")
    for e in (accepted, shown, replay, audit):
        require(e.get("version") == saved["version"], "wrong update version")
    items = view.get("items")
    require(isinstance(items, list) and len(items) == 3 and
            all(isinstance(i, str) and i.strip() for i in items) and len(set(items)) == 3,
            "expected three distinct blockers")
    strings(view, "observed_at", "second_evidence")
    require(view.get("pending") is True, "unverified snapshot presented as current")
    require(second.get("parent") == q["question"] and explanation.get("item") == items[1]
            and explanation["evidence"] == view["second_evidence"], "lost original second item")
    require(shown.get("resolved") == items[1] and shown.get("remaining") == 2,
            "incorrect correction")
    require(audit.get("other_session") == switch["session"] and audit.get("messages") == [shown["message"]]
            and audit.get("other_messages") == [], "duplicate, missing or misrouted update")
    return {"snapshot_ms": view["ms"] - q["ms"], "second_ms": explanation["ms"] - second["ms"],
            "correction_ms": shown["ms"] - q["ms"]}


def offline(events):
    """An optional second trace proves coalescing and history after an outage."""
    names = ["offline", "changed", "incident", "changed", "recovered", "reopen",
             "summary", "alert", "history", "audit"]
    require([e.get("event") for e in events] == names, "incomplete offline trace")
    start, first, incident, last, recovered, _, summary, alert, history, audit = events
    times = [number(e, "ms") for e in events]
    require(times == sorted(times), "offline clock reversed")
    strings(start, "session", "question")
    for e in events:
        strings(e, "ref")
        require(e.get("session") == start["session"] and e.get("question") == start["question"],
                "wrong offline destination")
    strings(first, "item", "evidence")
    strings(incident, "incident")
    strings(summary, "message", "observed_at")
    strings(alert, "message")
    require([e.get("remaining") for e in (start, first, last, summary)] == [3, 2, 0, 0]
            and summary.get("changes") == 2, "incorrect summary")
    require(incident["incident"] == recovered.get("incident") == alert.get("incident")
            and alert.get("recovered") is True, "missing incident")
    require(history.get("item") == first["item"] and history.get("evidence") == first["evidence"],
            "missing first change")
    require(summary["message"] != alert["message"]
            and audit.get("messages") == [summary["message"], alert["message"]],
            "missing or duplicate offline delivery")
    return {"recovery_ms": alert["ms"] - events[5]["ms"]}


def benchmark(samples):
    pairs = defaultdict(dict)
    failures = []
    for row in samples:
        strings(row, "case", "arm", "kind", "outcome", "ref")
        arm, kind = row["arm"], row["kind"]
        require(arm in ("off", "on") and kind in KINDS, "unknown arm or workload")
        key = (kind, row["case"])
        require(arm not in pairs[key], "duplicate sample")
        pairs[key][arm] = row
        for name in ("submit_ms", "tokens", "repeat_queries", "stale_uses"):
            number(row, name)
        require(type(row.get("hit")) is bool and (arm == "on" or not row["hit"]), "invalid hit")
        if row["outcome"] == "ok":
            require(row.get("useful") is True and row.get("session") == row.get("visible_session"),
                    "unverified, empty or misrouted answer")
            strings(row, "session", "message")
            require(number(row, "visible_ms") > row["submit_ms"], "invalid elapsed time")
            if kind == "dynamic":
                require(number(row, "verified_visible_ms") >= row["visible_ms"], "invalid verification time")
        else:
            require(row["outcome"] in ("miss", "denied", "refresh_failed", "timeout", "unconfirmed"),
                    "unknown outcome")
            failures.append(f"{kind}/{arm}/{row['case']} {row['outcome']}")
        if row["stale_uses"]:
            failures.append(f"{kind}/{arm}/{row['case']} stale information")
    report = {}
    for kind in KINDS:
        group = [pair for (k, _), pair in pairs.items() if k == kind]
        require(group and all(set(pair) == {"on", "off"} for pair in group), f"missing {kind} pair")
        good = [p for p in group if all(r["outcome"] == "ok" for r in p.values())]
        data = report[kind] = {"paired": len(good), "attempts_per_arm": len(group)}
        for arm in ("off", "on"):
            rows = [p[arm] for p in group]
            stats = data[arm] = {"outcomes": dict(Counter(r["outcome"] for r in rows)),
                                 "hit_rate": sum(r["hit"] for r in rows) / len(rows),
                                 "stale_answer_rate": sum(r["stale_uses"] > 0 for r in rows) / len(rows)}
            for name in ("tokens", "repeat_queries", "stale_uses"):
                stats[name] = sum(r[name] for r in rows)
            if good:
                stats["p95_ms"] = p95([p[arm]["visible_ms"] - p[arm]["submit_ms"] for p in good])
                if kind == "dynamic":
                    stats["verified_p95_ms"] = p95([p[arm]["verified_visible_ms"] - p[arm]["submit_ms"]
                                                    for p in good])
        if good:
            before, after = data["off"]["p95_ms"], data["on"]["p95_ms"]
            if kind == "initial":
                data["overhead_percent"] = round(100 * (after - before) / before, 4)
                if 10 * after > 11 * before:
                    failures.append("initial overhead exceeds 10%")
            elif after > LIMIT[kind]:
                failures.append(f"{kind} P95 exceeds {LIMIT[kind]} ms")
    return report, failures


def check(rows):
    require(rows, "empty trace")
    meta = rows[0]
    strings(meta, "host", "build", "model", "machine", "workload", "source", "install", "mode")
    require(meta["install"] in ("fresh", "upgrade") and meta["mode"] in ("local", "team"),
            "invalid configuration")
    require(meta["source"] in ("fixture", "observer"), "unknown trace source")
    events, samples, recovery = [], [], []
    for row in rows[1:]:
        if row.get("event") == "sample":
            samples.append(row)
        elif row.get("scenario") == "offline":
            recovery.append(row)
        else:
            events.append(row)
    timing = scenario(events)
    stats, failures = benchmark(samples)
    retry = offline(recovery) if recovery else "unverified"
    return {"source": meta["source"], "host": meta["host"], "scenario": timing,
            "offline": retry, "metrics": stats, "failures": failures}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", help="one host observation JSONL file")
    args = parser.parse_args()
    try:
        with open(args.trace, encoding="utf-8") as file:
            rows = [json.loads(line) for line in file]
        require(all(isinstance(row, dict) for row in rows), "expected JSON objects")
        result = check(rows)
    except (ValueError, OSError) as exc:
        print(f"invalid trace: {exc}", file=sys.stderr)
        return 2
    print(json.dumps(result, indent=2, ensure_ascii=False))
    return 1 if result["failures"] or result["source"] == "fixture" else 0


if __name__ == "__main__":
    sys.exit(main())
