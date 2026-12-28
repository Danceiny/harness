#!/usr/bin/env python3
"""The real claim history of one public repository, read as REC-07 events.

The history predates the protocol: its claims are sentences in comments, written by one shared
account, with no generation and no timeout. This adapter reads the desensitized comments and pull
requests under `history/` and says what each one is in the protocol's terms. It adds nothing the
record does not say: a claim it cannot place gets no executor, no run, no generation and no
timeout, which is how the judge will see it.

Two readings of one history:

    comments_only   what a reader of the comments alone can know. A sentence that says a worker
                    is gone is a plain comment: it starts a bounded check, it decides nothing.
    host_checks     the same history with the human annotation that the "gone" sentences came
                    from an out-of-band look at the orchestrator, promoted to host checks.

`history/annotations.json` holds that annotation and what a person read in the records the
adapter is held to. Standard library only; no network; no clock.
"""
from __future__ import annotations

import json
import os
import re

import claim_lease as cl

HERE = os.path.dirname(os.path.abspath(__file__))
HISTORY = os.path.join(HERE, "history")
MODES = ("comments_only", "host_checks")

CLAIM = re.compile(
    r"认领\s*#\d+|重新认领|^认领（|^认领\b|接手[^。\n]*#\d+|Claiming\s+#\d+|Claiming this task"
    r"|^Claimed\b|重启 worker[^。\n]*同一认领", re.M)
DISPATCH = re.compile(r"dispatch-[0-9a-f]{8}")
BRANCH = re.compile(r"(?:分支|branch)\s*`([^`]+)`")
BRANCH_HAS_WORK = re.compile(r"分支\s*`[^`]+`\s*上已有实现")
SAME_CLAIM = re.compile(r"同一认领")
# What a comment says about a worker that is gone; the group is the run it names, when it names one.
GONE = [
    (re.compile(r"的认领没有落地"), None),
    (re.compile(r"认领 worker (?:`([^`]+)` )?已不存在"), 1),
    (re.compile(r"原认领的 worker（dispatch `([^`]+)`）已不存在"), 1),
    (re.compile(r"原 worker `([^`]+)` 已不存在"), 1),
    (re.compile(r"评论的 worker 已不存在"), None),
    (re.compile(r"已失效 worker"), None),
]


def load_jsonl(name: str) -> list[dict]:
    return cl.read_jsonl(os.path.join(HISTORY, name))


def load_annotations() -> dict:
    with open(os.path.join(HISTORY, "annotations.json"), encoding="utf-8") as handle:
        return json.load(handle)


def _gone(text: str):
    """(where the sentence ends, the run it names or None) for the first 'gone' sentence."""
    best = None
    for pattern, group in GONE:
        found = pattern.search(text)
        if found and (best is None or found.start() < best[0]):
            best = (found.start(), found.end(), found.group(group) if group else None)
    return best


def read_claim(text: str) -> dict | None:
    """What one comment claims, or None when it claims nothing."""
    if not CLAIM.search(text):
        return None
    gone = _gone(text)
    head = text[:gone[0]] if gone else text
    tail = text[gone[1]:] if gone else text
    own = DISPATCH.findall(tail)
    if not own and not gone:
        own = DISPATCH.findall(text)
    branches = BRANCH.findall(tail)
    if not branches and gone and SAME_CLAIM.search(text):
        branches = BRANCH.findall(head)  # "执行同一认领": the branch of the claim it restates
    if not branches and not gone:
        branches = BRANCH.findall(text)
    return {
        "reclaim": bool(gone) or "重新认领" in text,
        "run": own[0] if own else "",
        "gone": bool(gone),
        "gone_run": (gone[2] or "") if gone else "",
        "branch": branches[0] if branches else "",
        "branch_has_work": bool(BRANCH_HAS_WORK.search(text)),
    }


def read_note(text: str) -> dict:
    gone = _gone(text)
    return {"gone": bool(gone), "gone_run": (gone[2] or "") if gone else ""}


def build(mode: str = "comments_only") -> dict:
    """{work_item: {"events": [...], "claims": [...]}} in the host's order, per work item."""
    if mode not in MODES:
        raise ValueError("mode is one of %s" % ", ".join(MODES))
    authority = "host" if mode == "host_checks" else "comment"
    comments = load_jsonl("comments.jsonl")
    pulls = load_jsonl("pulls.jsonl")
    by_item: dict[str, list[dict]] = {}
    for row in comments:
        by_item.setdefault(row["work_item"], []).append(row)
    out = {}
    for work_item in sorted(by_item):
        rows = sorted(by_item[work_item], key=lambda r: (r["at"], r["comment_id"]))
        records: list[dict] = []   # (at, order, event without seq)
        claims: list[dict] = []
        last_run = ""
        last_branch = ""
        for row in rows:
            text = row["text"]
            claim = read_claim(text)
            base = {"schema": cl.SCHEMA, "work_item": work_item, "at": row["at"],
                    "source": "issue_comment"}
            if claim is None:
                note = read_note(text)
                if note["gone"] and note["gone_run"]:
                    # A sentence about a run it names is aimed at that run. One that names none
                    # is not aimed at anything the judge can check: it stays a plain comment.
                    records.append((row["at"], 0, row["comment_id"], dict(
                        base, kind="check", executor="", run=note["gone_run"], result="gone",
                        authority=authority,
                        event_id="gh-comment-%d#check" % row["comment_id"],
                        evidence={"said_in": "gh-comment-%d" % row["comment_id"], "in": "note"})))
                    continue
                records.append((row["at"], 0, row["comment_id"], dict(
                    base, kind="note", executor="", run="",
                    event_id="gh-comment-%d#note" % row["comment_id"],
                    evidence={"gone": note["gone"]})))
                continue
            subject = claim["gone_run"] or last_run
            if claim["gone"]:
                records.append((row["at"], 0, row["comment_id"], dict(
                    base, kind="check", executor="", run=subject, result="gone",
                    authority=authority,
                    event_id="gh-comment-%d#check" % row["comment_id"],
                    evidence={"said_in": "gh-comment-%d" % row["comment_id"], "in": "claim"})))
            record = dict(base, kind="claim", executor="", run=claim["run"], generation=None,
                          timeout=None, event_id="gh-comment-%d#claim" % row["comment_id"],
                          evidence={"branch": claim["branch"], "reclaim": claim["reclaim"],
                                    "branch_has_work": claim["branch_has_work"],
                                    "comment_id": row["comment_id"]})
            records.append((row["at"], 1, row["comment_id"], record))
            claims.append({"comment_id": row["comment_id"], "at": row["at"], **claim})
            last_run, last_branch = claim["run"], claim["branch"] or last_branch
        for pull in [p for p in pulls if p["work_item"] == work_item]:
            producer = _producer(claims, pull)
            opened = dict(base, kind="pr", pr=pull["pr"], action="opened", executor="",
                          run=producer, at=pull["created_at"],
                          event_id="gh-pr-%d#opened" % pull["pr"], evidence={"head": pull["head"]})
            records.append((pull["created_at"], 2, pull["pr"], opened))
            if pull["merged_at"]:
                records.append((pull["merged_at"], 2, pull["pr"], dict(
                    base, kind="pr", pr=pull["pr"], action="merged", executor="", run=producer,
                    at=pull["merged_at"], event_id="gh-pr-%d#merged" % pull["pr"])))
            elif pull["closed_at"]:
                records.append((pull["closed_at"], 2, pull["pr"], dict(
                    base, kind="pr", pr=pull["pr"], action="closed", executor="", run=producer,
                    at=pull["closed_at"], event_id="gh-pr-%d#closed" % pull["pr"])))
        records.sort(key=lambda r: (r[0], r[1], r[2]))
        events = []
        for position, (_, _, _, record) in enumerate(records, start=1):
            record["seq"] = position
            events.append(record)
        out[work_item] = {"events": events, "claims": claims}
    return out


def gone_comment_ids(mode: str = "comments_only") -> list[int]:
    """The comments whose 'gone' sentence became a check event in this mode."""
    ids = []
    for work_item in build(mode).values():
        for event in work_item["events"]:
            if event["kind"] == "check":
                ids.append(int(event["event_id"].split("-")[2].split("#")[0]))
    return sorted(ids)


def _producer(claims: list[dict], pull: dict) -> str:
    """The run of the claim a pull request came from: the last one on its branch before it opened,
    else the last one before it opened."""
    before = [c for c in claims if c["at"] <= pull["created_at"]]
    on_branch = [c for c in before if c["branch"] and c["branch"] == pull["head"]]
    chosen = (on_branch or before or [None])[-1]
    return chosen["run"] if chosen else ""
