"""REC-02 (#420): a recheck that brings no new evidence is a hint to change strategy.

Read-only, offline, fixed clock. Ordered round records in, one decision document out; nothing is
written anywhere, and no wall clock is read.

The rule (`adjacent-pair-no-new-evidence`): for one acceptance gap, compare the evidence set a
round cites with the set the round before it cited. When the later round cites nothing the
earlier one did not, the two rounds are a pair without new evidence, and the decision carries a
`change_strategy` hint naming the gap and the two rounds. A round that brings new evidence starts
the count again from itself. A round record delivered again, unchanged, is not a round. A stream
that is out of order, or that redelivers a round number with other content, is refused as a whole.

CLI:
  python3 -B decide.py [FILE] [--now RFC3339] [--text]   # FILE defaults to stdin
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys

SCHEMA_ROUNDS = "harness.rec02.rounds/v1"
SCHEMA_DECISION = "harness.rec02.decision/v1"
SCHEMA_REFUSAL = "harness.rec02.refusal/v1"
RULE = "adjacent-pair-no-new-evidence"
ACTION = "change_strategy"
CONTINUE = "continue"

# Every reason a stream can be refused for. `schema.json` lists the same set.
REFUSAL_REASONS = (
    "not-json",
    "not-an-object",
    "schema",
    "bad-rounds",
    "missing-field",
    "bad-gap",
    "bad-round",
    "bad-timestamp",
    "bad-evidence",
    "out-of-order",
    "conflict",
)

# An evidence entry is a digest: 16 to 64 hex digits, optionally named by its algorithm. A fresh
# id per run (`E-20261220-aaf99a`) is not a digest: it changes however the evidence reads, so it
# could never show a recheck that brought nothing new.
_DIGEST = re.compile(r"^(?:[a-z0-9][a-z0-9+.-]{0,15}:)?[0-9a-f]{16,64}$")
_INSTANT = re.compile(r"^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,9}))?Z$")
_CONTROL = re.compile(r"[\x00-\x1f\x7f]")
_DAYS = (31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31)
_MAX_ROUND = 10 ** 9
_MAX_GAP = 200


class Refusal(ValueError):
    """The stream is not decided: its shape, order or content cannot be trusted."""

    def __init__(self, reason, detail, record=None, gap=None, round=None, order=None):
        super().__init__("%s: %s" % (reason, detail))
        if reason not in REFUSAL_REASONS:
            raise AssertionError("unknown refusal reason %r" % (reason,))
        self.reason = reason
        self.detail = detail
        self.record = record
        self.gap = gap
        self.round = round
        self.order = order

    def document(self):
        refusal = {
            "schema": SCHEMA_REFUSAL,
            "rule": RULE,
            "reason": self.reason,
            "detail": self.detail,
            "read_only": True,
        }
        if self.record is not None:
            refusal["record"] = self.record
        if self.gap is not None:
            refusal["gap"] = self.gap
        if self.round is not None:
            refusal["round"] = self.round
        if self.order is not None:
            refusal["order"] = self.order
        return refusal


def canonical(value):
    """The one byte string a JSON value is hashed and compared as."""
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def digest_of(value):
    return "sha256:" + hashlib.sha256(canonical(value).encode("utf-8")).hexdigest()


def _leap(year):
    return year % 4 == 0 and (year % 100 != 0 or year % 400 == 0)


def instant(text):
    """An RFC3339 instant in UTC, normalized so that two of them compare as strings.

    `2026-12-20T10:55:35Z` and `2026-12-20T10:55:35.000Z` are the same instant and normalize to
    the same string; anything else that is not `YYYY-MM-DDTHH:MM:SS[.fraction]Z` is refused.
    """
    if not isinstance(text, str):
        raise ValueError("not a string")
    found = _INSTANT.match(text)
    if not found:
        raise ValueError("not RFC3339 UTC (YYYY-MM-DDTHH:MM:SS[.fraction]Z)")
    year, month, day, hour, minute, second = (int(part) for part in found.groups()[:6])
    fraction = found.group(7) or ""
    days = _DAYS[month - 1] + (1 if month == 2 and _leap(year) else 0) if 1 <= month <= 12 else 0
    if not 1 <= day <= days or hour > 23 or minute > 59 or second > 60:
        raise ValueError("no such moment")
    return "%04d-%02d-%02dT%02d:%02d:%02d.%sZ" % (
        year, month, day, hour, minute, second, fraction.ljust(9, "0"))


def evidence_set(entries, record):
    """The digests a round cites, as a set. Empty is a round that cites nothing.

    A rejected entry is reported by where it was and how long it was, never by its text: it may
    be a path, a command or anything else a host passed by mistake, and a refusal is no reason to
    write it out.
    """
    if not isinstance(entries, list):
        raise Refusal("bad-evidence", "evidence must be a list of digests", record=record)
    found = set()
    for position, entry in enumerate(entries, 1):
        if not isinstance(entry, str):
            raise Refusal("bad-evidence", "evidence entry %d is not a string" % position,
                          record=record)
        token = entry.strip().lower()
        if not _DIGEST.match(token):
            raise Refusal(
                "bad-evidence",
                "evidence entry %d is not a digest (16 to 64 hex digits, optionally named by "
                "its algorithm): %d characters" % (position, len(entry)),
                record=record,
            )
        found.add(token)
    return frozenset(found)


def _round(record, index):
    """One round record as (gap, round number, normalized instant, evidence set)."""
    if not isinstance(record, dict):
        raise Refusal("not-an-object", "a round record is not an object", record=index)
    for field in ("gap", "round", "at", "evidence"):
        if field not in record:
            raise Refusal("missing-field", "a round record has no %r" % field, record=index)
    gap = record["gap"]
    if not isinstance(gap, str) or not gap or gap.strip() != gap or len(gap) > _MAX_GAP \
            or _CONTROL.search(gap):
        raise Refusal("bad-gap", "the gap id is not a plain non-empty string", record=index)
    number = record["round"]
    if type(number) is not int or not 1 <= number <= _MAX_ROUND:
        raise Refusal("bad-round", "the round number is not an integer from 1 up", record=index)
    try:
        at = instant(record["at"])
    except ValueError as error:
        raise Refusal("bad-timestamp", "the timestamp is %s" % error, record=index, gap=gap,
                      round=number)
    return gap, number, at, evidence_set(record["evidence"], index)


def _gap_state(gap):
    return {
        "gap": gap,
        "seen": {},          # round number -> (instant, evidence set) of the accepted round
        "duplicates": 0,
        "last_round": None,
        "last_at": None,
        "last_set": None,
        "last_new_round": None,
        "without_new": 0,    # consecutive rounds, ending at the latest, that added nothing new
        "trigger": None,
        "trail": [],
    }


def decide(rounds, now=None):
    """The decision document for ordered round records. Pure: the input is never changed.

    `now` is the fixed clock the document is dated by; without it the latest instant in the
    stream is used. Nothing here reads the wall clock.
    """
    evaluated_at = instant(now) if now is not None else None
    gaps = {}
    hints = []
    accepted = []
    duplicates = 0
    for index, record in enumerate(rounds):
        gap, number, at, evidence = _round(record, index)
        state = gaps.get(gap)
        if state is None:
            state = gaps[gap] = _gap_state(gap)
        token = (at, evidence)
        seen = state["seen"].get(number)
        if seen is not None:
            # The same event delivered again: not a round, not a hint, not a refusal.
            if seen != token:
                raise Refusal(
                    "conflict",
                    "round %d of this gap was delivered again with other content" % number,
                    record=index, gap=gap, round=number)
            state["duplicates"] += 1
            duplicates += 1
            continue
        if state["last_round"] is not None:
            if number < state["last_round"]:
                raise Refusal(
                    "out-of-order",
                    "round %d arrives after round %d of this gap" % (number, state["last_round"]),
                    record=index, gap=gap, round=number, order="round")
            if at < state["last_at"]:
                raise Refusal(
                    "out-of-order",
                    "round %d is dated before round %d of this gap" % (number, state["last_round"]),
                    record=index, gap=gap, round=number, order="time")
        previous = state["last_set"]
        added = evidence if previous is None else evidence - previous
        state["seen"][number] = token
        state["last_round"] = number
        state["last_at"] = at
        state["last_set"] = evidence
        state["trail"].append({
            "round": number,
            "at": at,
            "evidence_count": len(evidence),
            "evidence_digest": digest_of(sorted(evidence)),
            "added": len(added),
        })
        accepted.append({"gap": gap, "round": number, "at": at, "evidence": sorted(evidence)})
        if previous is None or added:
            state["last_new_round"] = number
            state["without_new"] = 0
            state["trigger"] = None      # the count starts again here: nothing is triggered now
            continue
        state["without_new"] += 1
        hint = {
            "action": ACTION,
            "gap": gap,
            "rounds": [state["trail"][-2]["round"], number],
            "at": [state["trail"][-2]["at"], at],
            "evidence_count": len(evidence),
            "evidence_digest": digest_of(sorted(evidence)),
            "rounds_without_new_evidence": state["without_new"],
            "message": (
                "缺口 %s：第 %d 轮与第 %d 轮之间没有新增证据（后一轮引用的 %d 条证据都在前一轮里，"
                "%s）；这是连续第 %d 轮没有新证据的复查，再复查同样的东西不会改变结论，建议改变策略。"
                % (gap, state["trail"][-2]["round"], number, len(evidence),
                   digest_of(sorted(evidence)), state["without_new"])
            ),
        }
        state["trigger"] = hint
        hints.append(hint)
    if evaluated_at is None and accepted:
        evaluated_at = max(entry["at"] for entry in accepted)
    rows = []
    for gap in sorted(gaps):
        state = gaps[gap]
        numbers = sorted(state["seen"])
        rows.append({
            "gap": gap,
            "rounds": len(numbers),
            "duplicates": state["duplicates"],
            "first_round": numbers[0],
            "last_round": numbers[-1],
            "last_new_evidence_round": state["last_new_round"],
            "rounds_without_new_evidence": state["without_new"],
            "verdict": ACTION if state["without_new"] else CONTINUE,
            "trigger": state["trigger"],
            "trail": state["trail"],
        })
    return {
        "schema": SCHEMA_DECISION,
        "rule": RULE,
        "evaluated_at": evaluated_at,
        "read_only": True,
        "rounds": len(accepted),
        "duplicates": duplicates,
        "input_digest": digest_of(accepted),
        "gaps": rows,
        "hints": hints,
    }


def load_rounds(text):
    """Round records from a JSON array, a single record, a versioned envelope, or JSON Lines.

    An object that carries `schema` or `rounds` is an envelope: its schema must be
    `harness.rec02.rounds/v1` and its `rounds` a list. JSON Lines is a stream of round records.
    """
    text = text.strip()
    if not text:
        return []
    try:
        parsed = json.loads(text)
    except ValueError as error:
        records = []
        for number, line in enumerate(text.splitlines(), 1):
            line = line.strip()
            if not line:
                continue
            try:
                row = json.loads(line)
            except ValueError as line_error:
                raise Refusal("not-json", "line %d is not JSON: %s" % (number, line_error),
                              record=number)
            if not isinstance(row, dict) or "schema" in row or "rounds" in row:
                raise Refusal("not-an-object",
                              "line %d is not a round record (a versioned envelope is one JSON "
                              "object, not a line of a stream)" % number, record=number)
            records.append(row)
        return records
    if isinstance(parsed, list):
        return parsed
    if not isinstance(parsed, dict):
        raise Refusal("not-an-object", "the input is neither a round record nor a list of them")
    if "schema" not in parsed and "rounds" not in parsed:
        return [parsed]
    if parsed.get("schema") != SCHEMA_ROUNDS:
        raise Refusal("schema", "unknown schema %r (expected %s)"
                      % (parsed.get("schema"), SCHEMA_ROUNDS))
    records = parsed.get("rounds")
    if not isinstance(records, list):
        raise Refusal("bad-rounds", "the envelope's `rounds` is not a list")
    return records


def render(decision):
    """The decision as lines a person reads: one per gap, naming the two rounds when there is a
    pair without new evidence."""
    if not decision["gaps"]:
        return "没有复查轮次：没有可判定的事。"
    lines = []
    for row in decision["gaps"]:
        if row["verdict"] == ACTION:
            lines.append("%s：%d 轮复查，第 %d 轮与第 %d 轮之间没有新增证据（连续 %d 轮）→ 改变策略"
                         % (row["gap"], row["rounds"], row["trigger"]["rounds"][0],
                            row["trigger"]["rounds"][1], row["rounds_without_new_evidence"]))
        else:
            lines.append("%s：%d 轮复查，最近一轮有新证据（第 %d 轮）→ 继续"
                         % (row["gap"], row["rounds"], row["last_new_evidence_round"]))
    return "\n".join(lines)


def _read(path):
    if path in (None, "-"):
        return sys.stdin.read()
    with open(path, "r", encoding="utf-8") as handle:
        return handle.read()


def main(argv=None):
    argv = sys.argv[1:] if argv is None else list(argv)
    parser = argparse.ArgumentParser(
        prog="decide.py",
        description="REC-02: ordered recheck rounds in, a read-only decision out. Writes nothing.",
    )
    parser.add_argument("file", nargs="?", default="-", help="rounds file (default: stdin)")
    parser.add_argument("--now", help="fixed clock the decision is dated by (RFC3339 UTC)")
    parser.add_argument("--text", action="store_true", help="print lines for a person, not JSON")
    args = parser.parse_args(argv)
    try:
        decision = decide(load_rounds(_read(args.file)), now=args.now)
    except Refusal as refusal:
        print(json.dumps(refusal.document(), indent=2, ensure_ascii=False, sort_keys=True))
        print("rec02: refused (%s): %s" % (refusal.reason, refusal.detail), file=sys.stderr)
        return 2
    except ValueError as error:
        print("rec02: refused (bad-timestamp): %s" % error, file=sys.stderr)
        return 2
    except OSError as error:
        print("rec02: %s" % error, file=sys.stderr)
        return 2
    if args.text:
        print(render(decision))
    else:
        print(json.dumps(decision, indent=2, ensure_ascii=False, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
