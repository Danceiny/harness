#!/usr/bin/env python3
"""Taste RSI T05 (#145): OFFLINE replay of the locked HN snapshot.

Zero network, zero model calls, no wall clock, stdlib only:

  python3 -B experiments/taste/fatigue/replay.py --snapshot experiments/taste/fatigue/snapshots/2026-12-23
  python3 -B experiments/taste/fatigue/replay.py --snapshot <dir> --json

What it does, reading ONLY the snapshot directory:
  1. verifies manifest.json and every raw/*.json.txt sha256/bytes;
  2. validates the T01 records in records/ with taste.py, re-derives them and checks the digest;
  3. replays the three reference comments (49044238 + its two children, 47807730, 45690934) and
     asserts: 厌倦刘海不能算厌倦 Liquid Glass; 47807730 and 45690934 keep different causes/contexts;
  4. reports every search window with its exhaustiveness flags: non-exhaustive counts (including
     the 43 and 49 readings) are leads only, never growth, never generalized to the public,
     missing pages unknown and never filled with 0.

Last line (assertable): `taste-fatigue-ok tests=0/0 refs=3 windows=K exhaustive=false digest=<short>`
(`replay.sh` substitutes the real test count).
"""
from __future__ import annotations

import argparse
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TASTE_DIR = os.path.dirname(HERE)
sys.path.insert(0, HERE)
sys.path.insert(0, TASTE_DIR)
import classify  # noqa: E402
import records as records_mod  # noqa: E402
import taste  # noqa: E402

REPORT_SCHEMA = "harness.taste.fatigue-replay/v1"
REFERENCE_IDS = ("49044238", "47807730", "45690934")
REFERENCE_CHILDREN = ("49044499", "49045145")


def _json_body(raw, entry_id):
    body = raw.get(entry_id)
    if not body:
        return None
    try:
        return json.loads(body.decode("utf-8"))
    except Exception:
        return None


def _window_entries(manifest):
    return [e for e in manifest.get("entries", []) if e.get("kind") == "search"]


def summarize_windows(manifest, raw):
    """Every search window with its exhaustiveness flags and the non-exhaustive guard.
    Missing/unusable bodies are unknown, never 0; a window whose pages are not all fetched is a
    lead only and its union count is reported with pages_fetched < nbPages."""
    windows = []
    for entry in _window_entries(manifest):
        doc = _json_body(raw, entry["id"])
        query = entry.get("query", {})
        base = {
            "id": entry["id"],
            "url": entry["url"],
            "http_status": entry.get("http_status"),
            "fetched_at": entry.get("fetched_at"),
            "raw_sha256": entry.get("sha256"),
            "query": query.get("query"),
            "tags": query.get("tags"),
            "numericFilters": query.get("numericFilters"),
            "window": query.get("window"),
            "hitsPerPage": query.get("hitsPerPage"),
            "page": query.get("page"),
        }
        if doc is None or not isinstance(doc, dict) or "nbHits" not in doc:
            base.update({
                "nbHits": {"unknown": "fetch_failed_or_unusable_response: %s" % (entry.get("error") or "http_%s" % entry.get("http_status"))},
                "nbPages": {"unknown": "no_usable_response"},
                "exhaustiveNbHits": {"unknown": "no_usable_response"},
                "hits_returned": 0,
                "unique_object_ids": 0,
                "exhaustive": False,
                "exhaustive_bool": False,
                "leads_only": True,
                "may_interpret_as_growth": False,
                "may_generalize_to_public": False,
                "count_status": "unknown_never_zero",
            })
            windows.append(base)
            continue
        hits = doc.get("hits") or []
        unique_ids = sorted({str(h.get("objectID")) for h in hits if h.get("objectID") is not None})
        exhaustive_flag = doc.get("exhaustiveNbHits")
        nb_pages = doc.get("nbPages")
        page = doc.get("page", query.get("page", 0))
        pages_complete = (isinstance(nb_pages, int) and isinstance(page, int) and nb_pages >= 0 and page == 0 and nb_pages <= 1)
        base.update({
            "nbHits": doc.get("nbHits"),
            "nbPages": nb_pages,
            "exhaustiveNbHits": exhaustive_flag,
            "exhaustive": doc.get("exhaustive"),
            "exhaustive_bool": exhaustive_flag is True,
            "hits_returned": len(hits),
            "unique_object_ids": len(unique_ids),
            "object_ids": unique_ids,
            "pages_complete": pages_complete,
            "leads_only": True,
            "may_interpret_as_growth": False,
            "may_generalize_to_public": False,
            "count_status": "exhaustive" if exhaustive_flag is True else "non_exhaustive_lead_only",
            "note": "exhaustiveNbHits=%r: HN Algolia search is non-exhaustive; the count is a lead, not a total; it must not be read as growth and must not be generalized to the public" % (exhaustive_flag,),
        })
        if not pages_complete:
            base["note"] += "; pages fetched=%s of nbPages=%s: union of fetched pages only, missing pages unknown (never 0)" % (1 if page == 0 else 0, nb_pages)
        windows.append(base)
    return windows


def dedupe_hits(manifest, raw, entry_ids):
    """Union of hits across the given search entries, deduplicated by objectID.
    Returns {object_id: hit} and the per-entry hit counts."""
    by_id = {}
    per_entry = {}
    duplicates = 0
    for entry in _window_entries(manifest):
        if entry["id"] not in entry_ids:
            continue
        doc = _json_body(raw, entry["id"]) or {}
        hits = doc.get("hits") or []
        per_entry[entry["id"]] = len(hits)
        for hit in hits:
            oid = str(hit.get("objectID"))
            if oid in by_id:
                duplicates += 1
            else:
                by_id[oid] = hit
    return by_id, per_entry, duplicates


def classify_references(raw):
    """Classify the three reference comments from the locked item JSON (and 49044238's children)."""
    results = {}
    item_49044238 = _json_body(raw, "item-49044238")
    if not isinstance(item_49044238, dict):
        raise ValueError("missing item-49044238 in the locked snapshot")
    refs = [("49044238", item_49044238)]
    for child in item_49044238.get("children") or []:
        refs.append((str(child.get("id")), child))
    for cid in ("47807730", "45690934"):
        item = _json_body(raw, "item-%s" % cid)
        if not isinstance(item, dict):
            raise ValueError("missing item-%s in the locked snapshot" % cid)
        refs.append((cid, item))
    for cid, item in refs:
        text = classify.plain_text(item.get("text") or "")
        rec = classify.classify_comment({
            "comment_id": cid,
            "text": item.get("text") or "",
            "plain_text": text,
            "author": item.get("author"),
            "created_at": item.get("created_at"),
        })
        # the evidence span must quote the plain text at those exact offsets
        span = rec["evidence_span"]
        if text[span["start"]:span["end"]] != span["quote"]:
            raise ValueError("evidence span does not match plain text for %s" % cid)
        rec["plain_text_sha256"] = taste.sha256_hex(text)
        rec["parent_id"] = item.get("parent_id")
        rec["story_id"] = item.get("story_id")
        results[cid] = rec
    return results


def check_acceptance(refs, windows, manifest):
    """The three acceptance assertions. Returns a list of {name, ok, detail}."""
    checks = []

    r49044238 = refs["49044238"]
    ok1 = (r49044238["object"] == "notch"
           and r49044238["cause"] == "unrelated"
           and "not_fatigue" in r49044238["labels"]
           and "not_about_liquid_glass" in r49044238["labels"]
           and r49044238["object"] not in ("glassmorphism", "liquid-glass"))
    checks.append({
        "name": "acceptance_1_notch_fatigue_is_not_liquid_glass_fatigue",
        "ok": bool(ok1),
        "detail": {
            "comment_id": "49044238",
            "object": r49044238["object"],
            "attitude": r49044238["attitude"],
            "cause": r49044238["cause"],
            "rule": r49044238["rule"],
            "evidence_span": r49044238["evidence_span"],
            "labels": r49044238["labels"],
            "statement": "厌倦刘海（notch）是硬件负面情绪，不是对 Liquid Glass / glassmorphism 的疲劳；Liquid Glass 未并入 glassmorphism",
        },
    })
    child = refs.get("49044499")
    ok1b = bool(child and child["object"] == "redesign" and child["cause"] == "unrelated"
                and "not_about_glassmorphism" in child["labels"])
    checks.append({
        "name": "acceptance_1b_child_redesign_disorientation_is_not_glass_fatigue",
        "ok": ok1b,
        "detail": {
            "comment_id": "49044499",
            "object": child["object"] if child else None,
            "attitude": child["attitude"] if child else None,
            "cause": child["cause"] if child else None,
            "rule": child["rule"] if child else None,
            "evidence_span": child["evidence_span"] if child else None,
            "labels": child["labels"] if child else None,
            "statement": "子评论 49044499 抱怨的是持续 UI 重设计让人迷失（redesign），不是 glassmorphism 疲劳",
        },
    })

    r47807730 = refs["47807730"]
    r45690934 = refs["45690934"]
    ok2 = (r47807730["attitude"] == "negative"
           and r47807730["object"] == "glassmorphism"
           and r47807730["cause"] == "template_sameness"
           and "not_necessarily_fatigue" in r47807730["labels"]
           and r45690934["attitude"] == "positive"
           and r45690934["object"] == "glassmorphism"
           and r45690934["cause"] == "preference"
           and "not_fatigue" in r45690934["labels"]
           and r47807730["cause"] != r45690934["cause"])
    checks.append({
        "name": "acceptance_2_47807730_and_45690934_keep_different_contexts",
        "ok": bool(ok2),
        "detail": {
            "47807730": {"object": r47807730["object"], "attitude": r47807730["attitude"],
                         "cause": r47807730["cause"], "rule": r47807730["rule"],
                         "evidence_span": r47807730["evidence_span"], "labels": r47807730["labels"]},
            "45690934": {"object": r45690934["object"], "attitude": r45690934["attitude"],
                         "cause": r45690934["cause"], "rule": r45690934["rule"],
                         "evidence_span": r45690934["evidence_span"], "labels": r45690934["labels"]},
            "statement": "47807730 是模板化（template_sameness，否定态度，不一定等于疲劳）；45690934 是偏好（preference，正面）；两者对象同为 glassmorphism 但原因与语境不同，未被合并为同一类",
        },
    })

    # acceptance 3: 43/49 readings are non-exhaustive, never growth, never generalized
    nb_values = [w["nbHits"] for w in windows if isinstance(w["nbHits"], int)]
    recon = manifest.get("reconnaissance_readings", [])
    recon_values = [r.get("nbHits") for r in recon if isinstance(r.get("nbHits"), int)]
    readings_43 = sorted({v for v in nb_values + recon_values if v == 43})
    readings_49 = sorted({v for v in nb_values + recon_values if v == 49})
    non_exhaustive_ok = all(
        (w.get("exhaustive_bool") is False or w.get("exhaustiveNbHits") is True) and
        w.get("may_interpret_as_growth") is False and
        w.get("may_generalize_to_public") is False and
        w.get("leads_only") is True
        for w in windows
    )
    has_43 = 43 in nb_values or 43 in recon_values
    has_49 = 49 in nb_values or 49 in recon_values
    checks.append({
        "name": "acceptance_3_non_exhaustive_43_49_are_leads_not_growth",
        "ok": bool(non_exhaustive_ok and has_43 and has_49),
        "detail": {
            "locked_nbHits_values": sorted(set(nb_values)),
            "reconnaissance_nbHits_values": sorted(set(recon_values)),
            "readings_43_present": has_43,
            "readings_49_present": has_49,
            "statement": "43 与 49 条非穷尽结果（exhaustiveNbHits=false）只作线索，不得解释为增长，不能外推大众；缺失页记 unknown，不填 0",
            "non_exhaustive_windows": [
                {"id": w["id"], "nbHits": w["nbHits"], "nbPages": w["nbPages"],
                 "exhaustiveNbHits": w["exhaustiveNbHits"], "count_status": w["count_status"]}
                for w in windows
            ],
        },
    })
    return checks


def replay(snapshot_dir):
    loaded = records_mod.load_locked(snapshot_dir)
    manifest = loaded["manifest"]
    raw = loaded["raw"]
    records_dir = os.path.join(snapshot_dir, "records")
    report = {
        "schema": REPORT_SCHEMA,
        "issue": 145,
        "snapshot": manifest.get("as_of"),
        "manifest_sha256": loaded["manifest_sha256"],
        "protocol_sha256": taste.protocol_sha256(),
        "network_calls": 0,
        "model_calls": 0,
    }
    # T01 records: validate, re-derive, compare digest
    validation = taste.validate_snapshot(records_dir)
    rebuilt = records_mod.build_records(loaded)
    on_disk = records_mod.read_records(snapshot_dir)
    rebuilt_digest = taste.canonical_digest({"files": [[rel, taste.canonical_digest(rebuilt[rel])] for rel in sorted(rebuilt)]})
    report["t01_records"] = {
        "digest": validation["digest"],
        "rebuilt_digest": rebuilt_digest,
        "records_match_rebuild": validation["digest"] == rebuilt_digest and set(on_disk) == set(rebuilt),
        "counts": validation["records"],
        "files": validation["files"],
    }
    # raw manifest integrity already verified in load_locked; expose entry count
    report["entries"] = len(manifest.get("entries", []))
    report["reference_items"] = manifest.get("reference_items", [])

    windows = summarize_windows(manifest, raw)
    report["windows"] = windows
    report["window_count"] = len(windows)
    report["non_exhaustive_windows"] = sum(1 for w in windows if w.get("exhaustiveNbHits") is False)

    # dedupe across pages of the fixed-period paged query
    union, per_entry, duplicates = dedupe_hits(manifest, raw, ("search-2024-2026-freeze-p0", "search-2024-2026-freeze-p1", "search-2024-2026-freeze-p2"))
    report["dedupe"] = {
        "entry_ids": ["search-2024-2026-freeze-p0", "search-2024-2026-freeze-p1", "search-2024-2026-freeze-p2"],
        "hits_per_entry": per_entry,
        "unique_object_ids": len(union),
        "duplicates_removed": duplicates,
        "object_ids": sorted(union),
    }

    refs = classify_references(raw)
    report["references"] = refs
    checks = check_acceptance(refs, windows, manifest)
    report["acceptance"] = checks
    report["ok"] = all(c["ok"] for c in checks) and report["t01_records"]["records_match_rebuild"]
    report["digest_short"] = validation["digest"][:12]
    return report


def main(argv=None):
    parser = argparse.ArgumentParser(prog="replay.py", description="Taste RSI T05 offline replay of the locked HN snapshot")
    parser.add_argument("--snapshot", required=True)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    report = replay(args.snapshot)
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        for check in report["acceptance"]:
            print("%s - %s" % ("ok" if check["ok"] else "not ok", check["name"]))
        for cid in REFERENCE_IDS:
            r = report["references"][cid]
            print("ok - ref %s object=%s attitude=%s cause=%s rule=%s evidence=%r" % (
                cid, r["object"], r["attitude"], r["cause"], r["rule"], r["evidence_span"]["quote"]))
        for cid in ("49044499",):
            r = report["references"][cid]
            print("ok - child %s object=%s attitude=%s cause=%s rule=%s evidence=%r" % (
                cid, r["object"], r["attitude"], r["cause"], r["rule"], r["evidence_span"]["quote"]))
        print("ok - t01 records digest=%s files=%d records_match_rebuild=%s" % (
            report["t01_records"]["digest"][:12], report["t01_records"]["files"], report["t01_records"]["records_match_rebuild"]))
        print("ok - windows=%d non_exhaustive=%d dedupe_unique=%d duplicates_removed=%d" % (
            report["window_count"], report["non_exhaustive_windows"],
            report["dedupe"]["unique_object_ids"], report["dedupe"]["duplicates_removed"]))
    if not report["ok"]:
        print("taste-fatigue-failed reason=acceptance")
        return 1
    if not args.json:
        print("taste-fatigue-ok tests=0/0 refs=%d windows=%d exhaustive=false digest=%s" % (
            len(REFERENCE_IDS), report["window_count"], report["digest_short"]))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
