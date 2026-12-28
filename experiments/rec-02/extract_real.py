r"""REC-02 (#420): the reference host derivation. Real history in, desensitized rounds out.

Reads JSON Lines on stdin: journal events (`kind` = `dod.check` and `kind` = `evidence`) and
evidence index records (objects with an `id` and a `head`, and no `kind`). Writes a
`harness.rec02.rounds/v1` envelope on stdout. It writes no file and reads nothing but stdin.

What a round is, and what it cites:

- A **round** is one journal `dod.check` event of the chosen project in which the acceptance item
  is still failing. Rounds of a gap are numbered 1, 2, 3 … in time order; the journal keeps no
  round number of its own.
- The **evidence set** of a round is the set of content digests of the task's evidence records
  dated at or before that round — everything the task's acceptance rests on at that moment. A
  recheck that ran the same check on the same tree with the same outcome adds no digest, and a
  recheck that recorded nothing adds none either.
- A **content digest** is the digest of an evidence record's `command`, `exit_code`, `head` and
  `label`, cut to its first 16 hex digits. Time and duration are left out: a run that took longer
  is not new evidence.

Nothing private leaves this script. The gap id is `gap-<12 hex of a digest of project, task and
item>`; evidence ids, commands, heads, task titles, session ids and the project name are never
written. What is written is a pseudonym, a round number, a timestamp and digests — beside the
acceptance item's own id (a short token such as `verify` or `D1`, anything else as `other`),
which is what tells a recheck of a rule apart from a recheck of a command.

The journal is alive: later sessions keep appending to it. `--until <instant>` reads the history
only up to that instant, so the same journal read a month later derives the same bytes.

  grep -h '"kind":"dod.check"\|"kind":"evidence"' <journal.jsonl> | cat - <index.jsonl> \
      | python3 -B extract_real.py --project <name> --until 2026-12-26T14:10:57Z
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys

import decide

DERIVATION = "rec02.extract_real/v1"
CONTENT_FIELDS = ("command", "exit_code", "head", "label")
ITEM = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,23}")
DIGEST_HEX = 16


def content_digest(record):
    """The record's content digest, cut to its first 16 hex digits.

    Sixteen digits tell two sets apart many times over, and the full 64 of 590 digests make the
    e-mail scan of `rust/tests/docs.rs` take minutes instead of milliseconds: its pattern runs on
    a backtracking engine whose cost explodes on a file this dense in word characters."""
    algorithm, _, digits = decide.digest_of(
        {field: record.get(field) for field in CONTENT_FIELDS}).partition(":")
    return "%s:%s" % (algorithm, digits[:DIGEST_HEX])


def gap_id(project, task, item):
    raw = "rec-02|%s|%s|%s" % (project, task, item)
    return "gap-" + hashlib.sha256(raw.encode("utf-8")).hexdigest()[:12]


def read_stream(lines, project, until=None):
    """The stream's check events, evidence events and index records, counted as they come.

    With `until` (a normalized instant) a row is read only when its own timestamp is at or
    before it; a row without a usable timestamp is then left out."""
    checks, evidence, index = [], {}, {}
    counts = {"check_events": 0, "evidence_events": 0, "index_records": 0}
    for line in lines:
        line = line.strip()
        if not line:
            continue
        try:
            row = json.loads(line)
        except ValueError:
            continue
        if not isinstance(row, dict):
            continue
        if until is not None:
            try:
                if decide.instant(row.get("ts") or row.get("at")) > until:
                    continue
            except (TypeError, ValueError):
                continue
        kind = row.get("kind")
        if kind == "dod.check":
            if row.get("project") == project and isinstance(row.get("failing"), list):
                counts["check_events"] += 1
                checks.append(row)
        elif kind == "evidence":
            if row.get("project") == project and isinstance(row.get("id"), str):
                counts["evidence_events"] += 1
                evidence[row["id"]] = row
        elif kind is None and isinstance(row.get("id"), str):
            counts["index_records"] += 1
            index[row["id"]] = row
    return checks, evidence, index, counts


def join_evidence(evidence, index):
    """Each evidence event with the index record of the same id; the record's fields win.

    Returns the merged records, how many had an index record, and how many had none."""
    joined, with_index, without_index = [], 0, 0
    for eid in sorted(evidence):
        event = evidence[eid]
        record = index.get(eid)
        if record is None:
            without_index += 1
        else:
            with_index += 1
        merged = dict(event)
        if record is not None:
            merged.update(record)
        merged["ts"] = event.get("ts") or (record or {}).get("at")
        if not isinstance(merged.get("task"), str) or not isinstance(merged.get("ts"), str):
            continue
        merged["content"] = content_digest(merged)
        joined.append(merged)
    return joined, with_index, without_index


def gap_times(checks):
    """The instants each (task, item) gap was rechecked and still failing, and how many check
    events were the same event written twice."""
    seen, collapsed = set(), 0
    by_gap = {}
    for check in checks:
        task, at = check.get("task"), check.get("ts")
        if not isinstance(task, str) or not isinstance(at, str):
            continue
        items = sorted({item for item in check["failing"] if isinstance(item, str)})
        token = (task, at, tuple(items))
        if token in seen:
            collapsed += 1
            continue
        seen.add(token)
        for item in items:
            by_gap.setdefault((task, item), []).append(at)
    return by_gap, collapsed


def build(lines, project, until=None):
    """The desensitized rounds of one project, the item each gap belongs to, and what the
    derivation saw and collapsed. `until` is a normalized instant, or None for all of it."""
    checks, evidence, index, counts = read_stream(lines, project, until)
    records, with_index, without_index = join_evidence(evidence, index)
    by_gap, collapsed_events = gap_times(checks)
    by_task = {}
    for record in records:
        by_task.setdefault(record["task"], []).append(record)
    for task in by_task:
        by_task[task].sort(key=lambda record: (record["ts"], record["content"]))

    rounds, gap_items = [], {}
    same_second = pairs_with_a_record = gaps = 0
    for (task, item) in sorted(by_gap):
        kept = []
        for at in sorted(by_gap[(task, item)]):
            if kept and kept[-1] == at:
                same_second += 1   # two rounds of one gap in one second: one is a redelivery
                continue
            kept.append(at)
        gaps += 1
        pseudonym = gap_id(project, task, item)
        gap_items[pseudonym] = item if ITEM.fullmatch(item) else "other"
        mine = by_task.get(task, [])
        for number, at in enumerate(kept, 1):
            cited = sorted({record["content"] for record in mine if record["ts"] <= at})
            rounds.append({"gap": pseudonym, "round": number, "at": at, "evidence": cited})
            if number > 1 and any(kept[number - 2] < record["ts"] <= at for record in mine):
                pairs_with_a_record += 1
    rounds.sort(key=lambda record: (record["gap"], record["round"]))
    counts.update({
        "evidence_joined": with_index,
        "evidence_unjoined": without_index,
        "duplicate_check_events_collapsed": collapsed_events,
        "same_second_rounds_collapsed": same_second,
        "pairs_with_a_record_between": pairs_with_a_record,
        "gaps": gaps,
        "rounds": len(rounds),
    })
    return {"rounds": rounds, "gap_items": gap_items, "counts": counts}


def rules():
    """What the derivation did, in words. A constant: nothing from the stream goes in here."""
    return {
        "round": "one journal dod.check event in which the item is still failing; "
                 "numbered 1, 2, 3 … per gap in time order",
        "evidence_set": "content digests of the task's evidence records dated at or "
                        "before the round (cumulative)",
        "content_digest_fields": list(CONTENT_FIELDS),
        "content_digest_length": "the first %d hex digits of the digest" % DIGEST_HEX,
        "gap_id": "gap-<first 12 hex digits of sha256('rec-02|' + project + '|' + task "
                  "+ '|' + item)>",
        "item": "the acceptance item's own id, or `other` when it is not a short token",
        "collapsed": "an identical check event, and two rounds of one gap within the "
                     "same second, each count once",
        "pairs_with_a_record_between": "adjacent rounds of a gap with at least one "
                                       "evidence record of the task dated after the "
                                       "earlier round and at or before the later one",
    }


def main(argv=None):
    parser = argparse.ArgumentParser(
        prog="extract_real.py",
        description="Real journal and evidence index on stdin, desensitized REC-02 rounds on stdout.",
    )
    parser.add_argument("--project", required=True, help="the project whose journal events to use")
    parser.add_argument("--until", help="read the history only up to this instant (RFC3339 UTC)")
    args = parser.parse_args(sys.argv[1:] if argv is None else list(argv))
    try:
        until = decide.instant(args.until) if args.until else None
    except ValueError as error:
        print("extract_real: --until is %s" % error, file=sys.stderr)
        return 2
    derived = build(sys.stdin, args.project, until)
    rounds, counts = derived["rounds"], derived["counts"]
    if not rounds:
        print("extract_real: no `dod.check` event of that project on stdin", file=sys.stderr)
        return 2
    envelope = {
        "schema": decide.SCHEMA_ROUNDS,
        "provenance": {
            "kind": "real-history",
            "desensitized": True,
            "derivation": DERIVATION,
            "until": until,
            "rules": rules(),
            "counts": counts,
            "gap_items": derived["gap_items"],
        },
        "rounds": rounds,
    }
    print(json.dumps(envelope, indent=2, ensure_ascii=False, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
