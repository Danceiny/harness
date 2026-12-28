#!/usr/bin/env python3
"""REC-08 (#503): real failure episodes from one public repository's record, read for replay.

The source is `experiments/rec-07/history/` (comments and pull requests of one public repository,
desensitized: account names removed, dispatch ids replaced by pseudonyms, bodies cut at 400
characters). That record predates any liveness signal: it has prose claims and pull requests,
and nothing else — no pid, no exit code, no result.is_error, no progress timestamp.

So this adapter derives `history/episodes.json` with only what the record says:

  * every work item's claims, in time order, with whether the claim is a re-claim and whether it
    says the previous worker is gone;
  * `host_check` is the REC-07 annotation: in `host_checks` replay mode an annotated "gone"
    sentence counts as the host's own confirmation that the old process ended. In
    `comments_only` mode it is a plain comment and confirms nothing;
  * the elapsed time from the last claim to the first "gone" statement is recorded as
    `unnoticed_seconds`: how long the lost executor went unnoticed by anyone;
  * pull requests on the work item, with their created / merged / closed times.

Nothing private is copied: no account, no dispatch id, no comment text. Standard library only;
no network; no clock.
"""
from __future__ import annotations

import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
SOURCE = os.path.join(os.path.dirname(HERE), "rec-07", "history")
OUTPUT = os.path.join(HERE, "history", "episodes.json")

SCHEMA = "harness.rec08.history/v1"


def _source_available() -> bool:
    return all(os.path.isfile(os.path.join(SOURCE, name))
               for name in ("comments.jsonl", "pulls.jsonl", "annotations.json"))


def _load_source():
    """Import REC-07's claim reader so 'claim' and 'gone' mean the same thing as in REC-07."""
    rec07 = os.path.join(os.path.dirname(HERE), "rec-07")
    if rec07 not in sys.path:
        sys.path.insert(0, rec07)
    import history_adapter as rec07_adapter  # noqa: E402
    return rec07_adapter


def _seconds(later: str, earlier: str) -> int:
    import liveness as lv
    return int((lv.parse_time(later) - lv.parse_time(earlier)).total_seconds())


def build() -> dict:
    """Derive the episodes document from REC-07's desensitized history."""
    adapter = _load_source()
    comments = adapter.load_jsonl("comments.jsonl")
    pulls = adapter.load_jsonl("pulls.jsonl")
    annotations = adapter.load_annotations()
    host_ids = set(annotations["host_checks"]["comment_ids"])

    by_item: dict = {}
    for row in comments:
        by_item.setdefault(row["work_item"], []).append(row)

    all_claims = 0
    episodes = []
    for work_item in sorted(by_item):
        rows = sorted(by_item[work_item], key=lambda r: (r["at"], r["comment_id"]))
        claims = []
        for row in rows:
            read = adapter.read_claim(row["text"])
            if read is None:
                continue
            all_claims += 1
            claims.append({
                "at": row["at"],
                "reclaim": bool(read["reclaim"]),
                "gone": bool(read["gone"]),
                "run_named": bool(read["run"]),
                "branch": read["branch"] or "",
                "branch_has_work": bool(read["branch_has_work"]),
                "host_check": row["comment_id"] in host_ids,
            })
        if not any(claim["gone"] for claim in claims):
            continue
        gone_at = [claim["at"] for claim in claims if claim["gone"]]
        first_claim_at = claims[0]["at"]
        item_pulls = sorted(
            ({"pr": p["pr"], "created_at": p["created_at"], "merged_at": p.get("merged_at"),
              "closed_at": p.get("closed_at")}
             for p in pulls if p["work_item"] == work_item),
            key=lambda p: (p["created_at"], p["pr"]),
        )
        episodes.append({
            "work_item": work_item,
            "claims": claims,
            "gone_statements": len(gone_at),
            "unnoticed_seconds": _seconds(gone_at[0], first_claim_at),
            "pulls": item_pulls,
        })

    reclaim_claims = sum(1 for w in by_item for c in [
        adapter.read_claim(r["text"]) for r in by_item[w]] if c and c["reclaim"])
    return {
        "schema": SCHEMA,
        "source": "desensitized from experiments/rec-07/history (one public repository's "
                  "comments and pull requests); no account, dispatch id, prompt or comment text",
        "derivation": "rec08.history_adapter/v1",
        "counts": {
            "work_items": len(by_item),
            "claims": all_claims,
            "items_with_gone_statement": len(episodes),
            "gone_claims": sum(e["gone_statements"] for e in episodes),
            "reclaims": reclaim_claims,
            "pulls_on_episodes": sum(len(e["pulls"]) for e in episodes),
            "host_checked_gone_claims": sum(
                1 for e in episodes for c in e["claims"] if c["gone"] and c["host_check"]),
            "episodes_with_two_gone_reclaims_within_minutes": sum(
                1 for e in episodes
                if sum(1 for c in e["claims"] if c["gone"]) >= 2
                and _seconds([c["at"] for c in e["claims"] if c["gone"]][1],
                             [c["at"] for c in e["claims"] if c["gone"]][0]) <= 120),
        },
        "episodes": episodes,
    }


def load() -> dict:
    with open(OUTPUT, "r", encoding="utf-8") as handle:
        return json.load(handle)


def main() -> int:
    if not _source_available():
        print("rec-08 history source unavailable: %s" % SOURCE, file=sys.stderr)
        return 2
    document = build()
    os.makedirs(os.path.dirname(OUTPUT), exist_ok=True)
    with open(OUTPUT, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(document, ensure_ascii=False, sort_keys=True, indent=2) + "\n")
    print("wrote %s: %d episodes, %d claims, %d work items" % (
        OUTPUT, len(document["episodes"]), document["counts"]["claims"],
        document["counts"]["work_items"]))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
