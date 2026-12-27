#!/usr/bin/env python3
"""REC-03 (#421): replay the synthetic delivery streams and report the decision for each.

Offline, read-only, fixed clock. Nothing here reads the wall clock, the network, a real home or
any product code; the only thing that ever writes is `--write`, and it writes one file:
`results/replay.json`.

    python3 -B replay.py                  every stream, checked against what was pinned before the run
    python3 -B replay.py --list           the streams and the decision each was written to reach
    python3 -B replay.py --stream NAME    one stream's whole decision, as JSON
    python3 -B replay.py --events FILE    a host's own stream (JSON array, object or lines; - is stdin)
    python3 -B replay.py --json           the summary numbers only
    python3 -B replay.py --write          rewrite results/replay.json
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import events  # noqa: E402
import stages  # noqa: E402

RESULTS = HERE / "results" / "replay.json"


def protocol() -> dict:
    return stages.load_protocol(HERE / "protocol.json")


def decide_all() -> dict:
    pinned = protocol()
    return {name: stages.replay(events.stream(name), pinned) for name in events.names()}


def _rollback_ok(decisions) -> bool:
    cleared = decisions["rollback_then_nothing"]
    reproved = decisions["rollback_then_reprove"]
    return bool(
        cleared["decision"] == "incomplete"
        and not cleared["recommend_completion"]
        and cleared["missing"] == list(stages.STAGES)
        and all(cleared["stages"][name]["status"] == "unproven" for name in stages.STAGES)
        and all(cleared["stages"][name]["reset"] is not None
                and cleared["stages"][name]["reset"]["by"] == "rollback" for name in stages.STAGES)
        and reproved["decision"] == "recommend_completion"
        and reproved["recommend_completion"]
        and len(reproved["rollbacks"]) == 1
        and reproved["stages"]["implemented"]["proof"]["commit"] == events.C2
    )


def _history_ok(decisions) -> bool:
    """After a rollback every event is still there, with the verdict it was given at the time."""
    for name in ("rollback_then_nothing", "rollback_stale_reproof", "rollback_then_reprove"):
        decision = decisions[name]
        stream = events.stream(name)
        audit = decision["audit"]
        if len(audit) != len(stream):
            return False
        if [entry["seq"] for entry in audit] != [event["seq"] for event in stream]:
            return False
        if [entry["event"] for entry in audit] != stream:
            return False
        if not decision["rollbacks"]:
            return False
        rollbacks = [entry for entry in audit if entry["kind"] == "rollback"]
        if len(rollbacks) != len(decision["rollbacks"]):
            return False
        # The proofs that the rollback cleared are still on record as accepted, not deleted.
        before = [entry for entry in audit if entry["kind"] != "rollback"
                  and entry["outcome"] == "accepted" and entry["seq"] < rollbacks[0]["seq"]]
        if len(before) < 5:
            return False
    return True


def verdict(decision) -> dict:
    """What a reader acts on: the decision, what is missing, and what each stage is proven by.

    The audit, the per-stage rejections and the position a proof sat at are diagnostics, not part
    of the verdict: a re-delivered event adds a line to the audit and shifts later positions, and
    must not move anything here.
    """
    return {
        "decision": decision["decision"],
        "recommend_completion": decision["recommend_completion"],
        "missing": decision["missing"],
        "stages": {name: {"status": stage["status"],
                          "proof": {key: value for key, value in (stage["proof"] or {}).items()
                                    if key != "seq"}}
                   for name, stage in decision["stages"].items()},
    }


def _idempotent(decisions) -> bool:
    """Replaying a stream again gives the same bytes, and a re-delivered event moves no verdict."""
    pinned = protocol()
    for name in events.names():
        stream = events.stream(name)
        if stages.render(stages.replay(stream, pinned)) != stages.render(stages.replay(stream, pinned)):
            return False
    complete = decisions["complete"]
    again = decisions["redelivered_duplicate"]
    if verdict(again) != verdict(complete):
        return False
    if again["stream"]["events"] != complete["stream"]["events"] + 1:
        return False
    duplicates = [entry for entry in again["audit"] if entry["reason"] == stages.REJECT_DUPLICATE_KEY]
    return len(duplicates) == 1


def summary(decisions) -> dict:
    counts = {"recommend_completion": 0, "incomplete": 0, "refused": 0}
    for decision in decisions.values():
        counts[decision["decision"]] += 1
    held = all(decisions[name]["decision"] == expected for name, expected in events.EXPECTED.items())
    return {
        "streams": len(decisions),
        "recommend": counts["recommend_completion"],
        "incomplete": counts["incomplete"],
        "refused": counts["refused"],
        "expected_held": held,
        "rollback_ok": _rollback_ok(decisions),
        "history_ok": _history_ok(decisions),
        "idempotent": _idempotent(decisions),
    }


def payload(decisions) -> dict:
    return {
        "schema": "rec03.replay/v1",
        "implementation": stages.IMPLEMENTATION,
        "protocol_sha256": stages.digest(protocol()),
        "summary": summary(decisions),
        "streams": decisions,
    }


def line(decisions) -> str:
    """The one line a reader (or a test) asserts on."""
    numbers = summary(decisions)
    return ("rec03-replay-ok streams=%d recommend=%d incomplete=%d refused=%d expected_held=%s "
            "rollback_ok=%s history_ok=%s idempotent=%s" % (
                numbers["streams"], numbers["recommend"], numbers["incomplete"], numbers["refused"],
                _flag(numbers["expected_held"]), _flag(numbers["rollback_ok"]),
                _flag(numbers["history_ok"]), _flag(numbers["idempotent"])))


def _flag(value) -> str:
    return "true" if value else "false"


def _read_events(path: str) -> list:
    text = sys.stdin.read() if path == "-" else Path(path).read_text(encoding="utf-8")
    return stages.parse_events(text)


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description="REC-03: decide the delivery stage from the business result.")
    parser.add_argument("--list", action="store_true", help="the streams and the decision each was written to reach")
    parser.add_argument("--stream", help="one stream's whole decision, as JSON")
    parser.add_argument("--events", help="a host's own stream (JSON array, object or lines; - is stdin)")
    parser.add_argument("--json", action="store_true", help="the summary numbers only")
    parser.add_argument("--write", action="store_true", help="rewrite results/replay.json")
    args = parser.parse_args(argv)

    if args.list:
        for name in events.names():
            print("%-26s %s" % (name, events.EXPECTED[name]))
        return 0
    if args.events:
        print(stages.render(stages.replay(_read_events(args.events), protocol())), end="")
        return 0
    if args.stream:
        if args.stream not in events.STREAMS:
            print("no stream named %r; --list shows them" % args.stream, file=sys.stderr)
            return 2
        print(stages.render(stages.replay(events.stream(args.stream), protocol())), end="")
        return 0

    decisions = decide_all()
    if args.write:
        RESULTS.parent.mkdir(parents=True, exist_ok=True)
        RESULTS.write_text(stages.render(payload(decisions)), encoding="utf-8")
        print("wrote %s" % RESULTS.name)
        return 0
    if args.json:
        print(json.dumps(summary(decisions), ensure_ascii=False, sort_keys=True))
        return 0

    problems = []
    for name in events.names():
        decision = decisions[name]
        expected = events.EXPECTED[name]
        held = decision["decision"] == expected
        print("%s - %s: %s%s" % ("ok" if held else "not ok", name, decision["decision"],
                                 "" if held else " (pinned: %s)" % expected))
        if not held:
            problems.append("%s reached %s, not %s" % (name, decision["decision"], expected))
    if not RESULTS.exists():
        problems.append("results/replay.json is missing: run with --write")
    elif RESULTS.read_text(encoding="utf-8") != stages.render(payload(decisions)):
        problems.append("results/replay.json is not what this replay produces")
    numbers = summary(decisions)
    for key in ("expected_held", "rollback_ok", "history_ok", "idempotent"):
        if not numbers[key]:
            problems.append("%s is false" % key)
    print(line(decisions))
    for problem in problems:
        print("not ok - %s" % problem, file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    raise SystemExit(main())
