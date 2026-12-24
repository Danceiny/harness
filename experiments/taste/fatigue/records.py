#!/usr/bin/env python3
"""Taste RSI T05 (#145): deterministic T01 record builder for the locked HN snapshot.

Reads only the locked snapshot directory (manifest.json + raw/*.json.txt); no network, no wall
clock. Writes `records/` as a valid T01 snapshot (styles, sources, observations, snapshot meta)
that `taste.py snapshot|replay` validates and that replay.py re-derives and compares.

  python3 -B experiments/taste/fatigue/records.py --snapshot experiments/taste/fatigue/snapshots/2026-12-23
  python3 -B experiments/taste/fatigue/records.py --snapshot <dir> --write   # (re)write records/

Why only per-year windows become T01 observations: T01 refuses a window that crosses the
exploration/holdout boundary (2026-01-01) or ends after the freeze instant (2026-12-23T17:00:00Z),
and refuses an observation with no window. The wide / all-time / post-freeze / paged readings stay
in manifest.json + replay.py's report and are never turned into T01 records.
"""
from __future__ import annotations

import argparse
import copy
import hashlib
import json
import os
import shutil
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TASTE_DIR = os.path.dirname(HERE)
sys.path.insert(0, TASTE_DIR)
import taste  # noqa: E402

SNAPSHOT_ID = "taste-t05-hn-locked-2026-12-23"
SOURCE_ID = "hn-algolia-glassmorphism-2026-12-23"
STYLE_IDS = ("glassmorphism", "liquid-glass")

DENOMINATOR_UNKNOWN = {"unknown": "HN Algolia search is not exhaustive; no public comment total exists"}
SAMPLE_UNKNOWN = {"unknown": "non_exhaustive_search_no_sample_size"}

# Windows that are wholly inside one T01 split window and end at or before the freeze instant.
PER_YEAR_OBSERVATIONS = {
    "search-2024": {"id": "O-taste-hn-glassmorphism-comments-2024", "split": "exploration"},
    "search-2025": {"id": "O-taste-hn-glassmorphism-comments-2025", "split": "exploration"},
    "search-2026": {"id": "O-taste-hn-glassmorphism-comments-2026-to-freeze", "split": "holdout"},
}

CAN_ESTABLISH = [
    "fixed-period paginated HN comments matching a query and their counts (comment_count), with pagination and exhaustiveness flags kept",
    "public comment text for classification of object, attitude, cause and evidence span",
]
CANNOT_ESTABLISH = [
    "general public opinion",
    "population fatigue without independent calibration",
    "growth or trend from non-exhaustive counts",
    "demand",
]


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def load_locked(snapshot_dir):
    """Load manifest.json + raw bodies and verify every sha256 and byte count. Offline only."""
    manifest_path = os.path.join(snapshot_dir, "manifest.json")
    if not os.path.isfile(manifest_path):
        raise ValueError("missing manifest.json in %s" % snapshot_dir)
    with open(manifest_path, "rb") as handle:
        manifest_bytes = handle.read()
    manifest = json.loads(manifest_bytes.decode("utf-8"))
    if manifest.get("schema") != "harness.taste.hn-manifest/v1":
        raise ValueError("unexpected manifest schema %r" % manifest.get("schema"))
    raw = {}
    for entry in manifest.get("entries", []):
        rel = entry.get("raw_path") or ("raw/%s.json.txt" % entry["id"])
        path = os.path.join(snapshot_dir, rel)
        if not os.path.isfile(path):
            if entry.get("error") or not entry.get("http_status"):
                raw[entry["id"]] = b""
                continue
            raise ValueError("missing raw file %s" % rel)
        with open(path, "rb") as handle:
            body = handle.read()
        if sha256_bytes(body) != entry.get("sha256") or len(body) != entry.get("bytes"):
            raise ValueError("raw %s does not match manifest sha256/bytes" % entry["id"])
        raw[entry["id"]] = body
    return {"dir": snapshot_dir, "manifest": manifest, "manifest_sha256": sha256_bytes(manifest_bytes), "raw": raw}


def _entry_window(entry):
    """(start, end) instants for a search entry's declared window, or None when it is not a
    fixed closed period (all-time, upper-bound-only)."""
    window = entry.get("query", {}).get("window", "")
    if ".." not in window:
        return None
    start, end = window.split("..", 1)
    if not (taste.INSTANT_RE.match(start) and taste.INSTANT_RE.match(end)):
        return None
    return start, end


def _usable_pagination(entry, body):
    """Pagination flags for a search entry; unknown when the body is unusable or HTTP failed."""
    if entry.get("error") or entry.get("http_status") != 200 or not body:
        return None
    try:
        doc = json.loads(body.decode("utf-8"))
    except Exception:
        return None
    if not isinstance(doc, dict) or "nbHits" not in doc:
        return None
    return doc


def build_source(manifest, manifest_sha256):
    return {
        "schema": "harness.taste.source/v1",
        "id": SOURCE_ID,
        "kind": "hackernews_algolia",
        "version": manifest_sha256,
        "endpoint": {
            "url": "https://hn.algolia.com/api/v1/search_by_date",
            "method": "GET",
            "query": {"query": "glassmorphism", "tags": "comment", "hitsPerPage": 100},
            "notes": "search_by_date over fixed created_at_i windows; pagination and exhaustiveness flags are recorded verbatim; HN Algolia search is non-exhaustive",
        },
        "authorization_scope": "public_no_auth",
        "rate_limit": {"max_requests": 30, "per_window_seconds": 60, "min_interval_seconds": 1.2},
        "cache_freshness": {"max_age_seconds": 3600, "revalidate": True},
        "enabled": True,
        "can_establish": CAN_ESTABLISH,
        "cannot_establish": CANNOT_ESTABLISH,
        "synthetic": False,
        "visibility": "public",
        "provenance": {
            "defined_by": "Taste RSI T05 (#145), Danceiny/harness",
            "defined_at": manifest["as_of"],
            "synthetic": False,
            "notes": "locked HN Algolia snapshot fetched online by fatigue/fetch.py; replayed offline",
        },
    }


def build_observations(manifest, manifest_sha256, raw):
    """One T01 observation per per-year window that has a usable response. A failed or unusable
    response becomes an explicit unknown value, never 0."""
    observations = []
    for entry in manifest.get("entries", []):
        spec = PER_YEAR_OBSERVATIONS.get(entry["id"])
        if not spec:
            continue
        window = _entry_window(entry)
        start, end = window
        doc = _usable_pagination(entry, raw.get(entry["id"], b""))
        if doc is None:
            value = {"unknown": "fetch_failed_or_unusable_response: %s" % (entry.get("error") or "http_%s" % entry.get("http_status"))}
            payload = {"query": entry.get("query", {}).get("query"), "tags": entry.get("query", {}).get("tags"),
                       "numericFilters": entry.get("query", {}).get("numericFilters"),
                       "window": {"start": start, "end": end}, "exhaustiveNbHits": None, "exhaustive": None,
                       "raw_sha256": entry.get("sha256"), "synthetic": False}
        else:
            value = doc["nbHits"]
            payload = {
                "query": entry["query"]["query"],
                "tags": entry["query"]["tags"],
                "numericFilters": entry["query"]["numericFilters"],
                "hitsPerPage": doc.get("hitsPerPage"),
                "page": doc.get("page"),
                "window": {"start": start, "end": end},
                "nbHits": doc.get("nbHits"),
                "nbPages": doc.get("nbPages"),
                "hits_returned": len(doc.get("hits") or []),
                "exhaustiveNbHits": doc.get("exhaustiveNbHits"),
                "exhaustive": doc.get("exhaustive"),
                "search_response_sha256": entry["sha256"],
                "synthetic": False,
            }
        obs = {
            "schema": "harness.taste.observation/v1",
            "id": spec["id"],
            "style_id": "glassmorphism",
            "source_id": SOURCE_ID,
            "source_version": manifest_sha256,
            "collected_at": entry["fetched_at"],
            "event_at": end,
            "window": {"start": start, "end": end},
            "region": "global",
            "unit": "comment_count",
            "unit_scale": "count",
            "denominator": copy.deepcopy(DENOMINATOR_UNKNOWN),
            "value": value,
            "sample_size": copy.deepcopy(SAMPLE_UNKNOWN),
            "content_digest": taste.canonical_digest(payload),
            "payload": payload,
            "visibility": "public",
            "authorization_scope": "public_no_auth",
            "evidence": {
                "url": entry["url"],
                "query": {
                    "query": entry["query"]["query"],
                    "tags": entry["query"]["tags"],
                    "numericFilters": entry["query"]["numericFilters"],
                    "hitsPerPage": entry["query"]["hitsPerPage"],
                    "page": entry["query"]["page"],
                },
                "response_digest": entry["sha256"],
                "notes": "exhaustiveNbHits=false: HN Algolia search is non-exhaustive; this count is a lead, not a total; it must not be read as growth and must not be generalized to the public",
            },
            "synthetic": False,
            "notes": "per-year window %s..%s; non-exhaustive comment_count; denominator and sample_size are unknown, not zero" % (start, end),
        }
        observations.append(obs)
    return observations


def build_records(loaded):
    """All T01 records for the snapshot: {relative path -> record dict}."""
    manifest = loaded["manifest"]
    manifest_sha = loaded["manifest_sha256"]
    raw = loaded["raw"]
    records = {}
    for style_id in STYLE_IDS:
        with open(os.path.join(TASTE_DIR, "styles", "%s.json" % style_id), encoding="utf-8") as handle:
            records["styles/%s.json" % style_id] = json.load(handle)
    records["sources/%s.json" % SOURCE_ID] = build_source(manifest, manifest_sha)
    observations = build_observations(manifest, manifest_sha, raw)
    for obs in observations:
        records["observations/%s.json" % obs["id"]] = obs
    meta = {
        "schema": "harness.taste.snapshot/v1",
        "id": SNAPSHOT_ID,
        "as_of": manifest["as_of"],
        "protocol_sha256": taste.protocol_sha256(),
        "synthetic": False,
        "visibility": "public",
        "sources": [SOURCE_ID],
        "styles": list(STYLE_IDS),
        "description": "Taste RSI T05 (#145) locked HN Algolia snapshot 2026-12-23: per-year glassmorphism comment counts (non-exhaustive, exhaustiveNbHits=false) and public comment text for fatigue-signal classification; live measurements, not synthetic.",
        "record_count": len(records) + 1,
    }
    records["snapshot.json"] = meta
    return records


def write_records(snapshot_dir, records):
    out = os.path.join(snapshot_dir, "records")
    if os.path.isdir(out):
        shutil.rmtree(out)
    for rel in sorted(records):
        path = os.path.join(out, rel)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as handle:
            json.dump(records[rel], handle, indent=2, sort_keys=True, ensure_ascii=False)
            handle.write("\n")
    return out


def read_records(snapshot_dir):
    out = os.path.join(snapshot_dir, "records")
    records = {}
    for root, dirs, names in os.walk(out):
        dirs.sort()
        for name in sorted(names):
            if name.endswith(".json"):
                full = os.path.join(root, name)
                rel = os.path.relpath(full, out).replace(os.sep, "/")
                with open(full, encoding="utf-8") as handle:
                    records[rel] = json.load(handle)
    return records


def main(argv=None):
    parser = argparse.ArgumentParser(prog="records.py", description="Taste RSI T05 T01 record builder (offline)")
    parser.add_argument("--snapshot", required=True, help="locked snapshot directory (manifest.json + raw/)")
    parser.add_argument("--write", action="store_true", help="write records/ into the snapshot directory")
    args = parser.parse_args(argv)
    loaded = load_locked(args.snapshot)
    records = build_records(loaded)
    if args.write:
        out = write_records(args.snapshot, records)
        print("ok - wrote %d records to %s" % (len(records), out))
    report = taste.validate_snapshot(os.path.join(args.snapshot, "records"))
    print("ok - records valid: %d files, digest=%s" % (report["files"], report["digest"][:12]))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
