#!/usr/bin/env python3
"""Taste RSI T05 (#145): ONLINE fetch of the locked HN Algolia snapshot.

This is the ONLY online script in the T05 package and it is never run by tests or replay:

  python3 -B experiments/taste/fatigue/fetch.py --out experiments/taste/fatigue/snapshots/2026-12-23

It fetches, politely (one request at a time, a pause between requests, a handful of requests):
  * the three reference comments through `items/<id>` (the item JSON carries its children);
  * fixed-period `search_by_date` pages for the glassmorphism comment query, recording the
    exhaustiveness flags (`nbHits`, `nbPages`, `hitsPerPage`, `exhaustiveNbHits`, `exhaustive`).

It writes only `raw/*.json.txt` and `manifest.json`; it never writes T01 records and never
touches the network in any other mode. Public HN comment text only: no profiles, no e-mails, no
personal data beyond the public author handle needed to identify the comment.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
TASTE_DIR = os.path.dirname(HERE)
sys.path.insert(0, TASTE_DIR)
import taste  # noqa: E402  (T01 frozen protocol hash; imported, never re-implemented)

MANIFEST_SCHEMA = "harness.taste.hn-manifest/v1"
USER_AGENT = "harness-taste-t05/1.0 (+https://github.com/Danceiny/harness issue 145; public read-only)"
API = "https://hn.algolia.com/api/v1"
SLEEP_SECONDS = 1.2
TIMEOUT_SECONDS = 40

# Fixed periods (epoch seconds, UTC). The freeze instant is the T01 protocol's 2026-12-23T17:00:00Z.
T_FREEZE = 1798045200      # 2026-12-23T17:00:00Z
T_2024 = 1704067200        # 2024-01-01T00:00:00Z
T_2025 = 1735689600        # 2025-01-01T00:00:00Z
T_2026 = 1767225600        # 2026-01-01T00:00:00Z
T_2026_12_24 = 1798070400  # 2026-12-24T00:00:00Z
T_2026_END = 1798761599    # 2026-12-31T23:59:59Z

REFERENCE_ITEMS = (
    {"id": "item-49044238", "item_id": 49044238, "role": "reference: notch/Liquid Glass negativity is not glassmorphism fatigue; children 49044499 and 49045145 travel with it"},
    {"id": "item-47807730", "item_id": 47807730, "role": "reference: template/sameness (cliché) about glassmorphism"},
    {"id": "item-45690934", "item_id": 45690934, "role": "reference: positive preference for glassmorphism"},
)

# Readings observed during online reconnaissance (2026-12-24T02:50Z..04:20Z) that were NOT
# reproducible on demand: the same non-exhaustive query drifts between requests (nbHits 43, 46,
# 48, 49, 50 were all seen for the identical all-time query). Recorded here verbatim so the 49
# reading the issue names stays traceable; the locked raw pages are what `fetch.py` got.
RECONNAISSANCE_READINGS = (
    {"query": "glassmorphism", "tags": "comment", "numeric_filters": None, "hits_per_page": 40,
     "nbHits": 49, "nbPages": 2, "exhaustiveNbHits": False, "observed_at": "2026-12-24T03:02:00Z",
     "note": "all-time query, hitsPerPage=40; returned 49 once, 46/50 on other requests"},
    {"query": "glassmorphism", "tags": "comment", "numeric_filters": "created_at_i<1798070400", "hits_per_page": 100,
     "nbHits": 49, "nbPages": 1, "exhaustiveNbHits": False, "observed_at": "2026-12-24T03:07:00Z",
     "note": "upper bound 2026-12-24T00:00:00Z only; returned 49 once, 43/48/50 on other requests"},
    {"query": "glassmorphism", "tags": "comment", "numeric_filters": None, "hits_per_page": 100,
     "nbHits": 49, "nbPages": 1, "exhaustiveNbHits": False, "observed_at": "2026-12-24T04:17:00Z",
     "note": "all-time query, hitsPerPage=100; returned 49 once, 43/45/46/50 on other requests"},
)

# Fixed-period search_by_date queries. `numeric_filters` is None for all-time (no created_at filter).
SEARCH_QUERIES = (
    {"id": "search-2024", "query": "glassmorphism", "tags": "comment", "window": "2024-01-01T00:00:00Z..2024-12-31T23:59:59Z",
     "numeric_filters": "created_at_i>=%d,created_at_i<%d" % (T_2024, T_2025), "hits_per_page": 100, "page": 0},
    {"id": "search-2025", "query": "glassmorphism", "tags": "comment", "window": "2025-01-01T00:00:00Z..2025-12-31T23:59:59Z",
     "numeric_filters": "created_at_i>=%d,created_at_i<%d" % (T_2025, T_2026), "hits_per_page": 100, "page": 0},
    {"id": "search-2026", "query": "glassmorphism", "tags": "comment", "window": "2026-01-01T00:00:00Z..2026-12-23T17:00:00Z",
     "numeric_filters": "created_at_i>=%d,created_at_i<%d" % (T_2026, T_FREEZE), "hits_per_page": 100, "page": 0},
    {"id": "search-2024-2026-freeze", "query": "glassmorphism", "tags": "comment", "window": "2024-01-01T00:00:00Z..2026-12-23T17:00:00Z",
     "numeric_filters": "created_at_i>=%d,created_at_i<%d" % (T_2024, T_FREEZE), "hits_per_page": 100, "page": 0},
    {"id": "search-2024-2026-1224", "query": "glassmorphism", "tags": "comment", "window": "2024-01-01T00:00:00Z..2026-12-24T00:00:00Z",
     "numeric_filters": "created_at_i>=%d,created_at_i<%d" % (T_2024, T_2026_12_24), "hits_per_page": 100, "page": 0},
    {"id": "search-alltime", "query": "glassmorphism", "tags": "comment", "window": "all-time (no created_at_i filter)",
     "numeric_filters": None, "hits_per_page": 100, "page": 0},
    {"id": "search-2024-2026-freeze-p0", "query": "glassmorphism", "tags": "comment", "window": "2024-01-01T00:00:00Z..2026-12-23T17:00:00Z",
     "numeric_filters": "created_at_i>=%d,created_at_i<%d" % (T_2024, T_FREEZE), "hits_per_page": 20, "page": 0},
    {"id": "search-2024-2026-freeze-p1", "query": "glassmorphism", "tags": "comment", "window": "2024-01-01T00:00:00Z..2026-12-23T17:00:00Z",
     "numeric_filters": "created_at_i>=%d,created_at_i<%d" % (T_2024, T_FREEZE), "hits_per_page": 20, "page": 1},
    {"id": "search-2024-2026-freeze-p2", "query": "glassmorphism", "tags": "comment", "window": "2024-01-01T00:00:00Z..2026-12-23T17:00:00Z",
     "numeric_filters": "created_at_i>=%d,created_at_i<%d" % (T_2024, T_FREEZE), "hits_per_page": 20, "page": 2},
    # Unstable non-exhaustive probes: during reconnaissance (2026-12-24T02:50Z..04:20Z) these
    # queries returned nbHits 49 at least once; the repeat entry re-fetches the identical all-time
    # query (same URL as search-alltime) to check whether the body is stable within one fetch.
    {"id": "search-alltime-hpp40", "query": "glassmorphism", "tags": "comment", "window": "all-time (no created_at_i filter)",
     "numeric_filters": None, "hits_per_page": 40, "page": 0},
    {"id": "search-upper-1224", "query": "glassmorphism", "tags": "comment", "window": "..2026-12-24T00:00:00Z (upper bound only)",
     "numeric_filters": "created_at_i<%d" % T_2026_12_24, "hits_per_page": 100, "page": 0},
    {"id": "search-alltime-repeat", "query": "glassmorphism", "tags": "comment", "window": "all-time (no created_at_i filter); identical query re-fetched to check count stability",
     "numeric_filters": None, "hits_per_page": 100, "page": 0},
)


def _now():
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _sha256(body):
    return hashlib.sha256(body).hexdigest()


def item_url(item_id):
    return "%s/items/%d" % (API, item_id)


def search_url(query):
    import urllib.parse
    params = [("query", query["query"]), ("tags", query["tags"]),
              ("hitsPerPage", str(query["hits_per_page"])), ("page", str(query["page"]))]
    if query.get("numeric_filters"):
        params.append(("numericFilters", query["numeric_filters"]))
    return "%s/search_by_date?%s" % (API, urllib.parse.urlencode(params))


def urllib_fetcher(url, timeout=TIMEOUT_SECONDS, tries=3):
    """One GET with small retry on transport errors. Returns {status, headers, body, error}."""
    last_error = None
    for attempt in range(tries):
        if attempt:
            time.sleep(1.5 * attempt)
        request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT, "Accept": "application/json"})
        try:
            with urllib.request.urlopen(request, timeout=timeout) as response:
                body = response.read()
                headers = {k.lower(): v for k, v in response.headers.items()}
                return {"status": response.status, "headers": headers, "body": body, "error": None}
        except urllib.error.HTTPError as exc:
            try:
                body = exc.read()
            except Exception:  # pragma: no cover - defensive
                body = b""
            headers = {k.lower(): v for k, v in (exc.headers or {}).items()}
            return {"status": exc.code, "headers": headers, "body": body, "error": "http_%d" % exc.code}
        except Exception as exc:  # URLError, timeout, reset, SSL EOF
            last_error = "%s: %s" % (type(exc).__name__, exc)
    return {"status": 0, "headers": {}, "body": b"", "error": last_error}


VERSION_HEADERS = ("etag", "last-modified", "date", "cache-control", "expires",
                   "x-ratelimit-limit", "x-ratelimit-remaining", "x-ratelimit-reset")


def _version(headers):
    return {k: headers[k] for k in VERSION_HEADERS if k in headers}


def fetch_all(out_dir, fetcher=None, sleep=None, now=None):
    """Fetch every planned URL once and write raw/*.json.txt + manifest.json into out_dir.
    Returns the manifest. `fetcher`, `sleep`, `now` are injectable so tests use a fake and never
    touch the network."""
    fetcher = fetcher or urllib_fetcher
    sleep = sleep if sleep is not None else time.sleep
    now = now or _now
    raw_dir = os.path.join(out_dir, "raw")
    os.makedirs(raw_dir, exist_ok=True)
    entries = []
    plan = []
    for spec in REFERENCE_ITEMS:
        plan.append({"kind": "item", "id": spec["id"], "url": item_url(spec["item_id"]),
                     "role": spec["role"], "item_id": spec["item_id"]})
    for query in SEARCH_QUERIES:
        plan.append({"kind": "search", "id": query["id"], "url": search_url(query), "query": query})

    first = True
    for item in plan:
        if not first:
            sleep(SLEEP_SECONDS)
        first = False
        fetched_at = now()
        response = fetcher(item["url"])
        status = int(response.get("status") or 0)
        body = response.get("body") or b""
        error = response.get("error")
        if error is None and status != 200:
            error = "http_%d" % status
        raw_path = "raw/%s.json.txt" % item["id"]
        entry = {
            "id": item["id"],
            "kind": item["kind"],
            "url": item["url"],
            "http_status": status,
            "fetched_at": fetched_at,
            "sha256": _sha256(body),
            "bytes": len(body),
            "raw_path": raw_path,
            "version": _version(response.get("headers") or {}),
        }
        if error is not None:
            entry["error"] = error
        if item["kind"] == "item":
            entry["item_id"] = item["item_id"]
            entry["role"] = item["role"]
        else:
            q = item["query"]
            entry["query"] = {"query": q["query"], "tags": q["tags"], "numericFilters": q["numeric_filters"],
                              "hitsPerPage": q["hits_per_page"], "page": q["page"], "window": q["window"]}
            # Save the exhaustiveness flags the API reported, verbatim; unknown if the body is unusable.
            parsed = _try_json(body)
            if isinstance(parsed, dict) and "nbHits" in parsed:
                entry["pagination"] = {
                    "nbHits": parsed.get("nbHits"),
                    "nbPages": parsed.get("nbPages"),
                    "hitsPerPage": parsed.get("hitsPerPage"),
                    "page": parsed.get("page"),
                    "exhaustiveNbHits": parsed.get("exhaustiveNbHits"),
                    "exhaustive": parsed.get("exhaustive"),
                    "hits_returned": len(parsed.get("hits") or []),
                }
            else:
                entry["pagination"] = {"unknown": "response_body_unusable"}
        with open(os.path.join(out_dir, raw_path), "wb") as handle:
            handle.write(body)
        entries.append(entry)

    manifest = {
        "schema": MANIFEST_SCHEMA,
        "issue": 145,
        "as_of": max(e["fetched_at"] for e in entries if e.get("fetched_at")),
        "protocol_sha256": taste.protocol_sha256(),
        "api": API,
        "user_agent": USER_AGENT,
        "sleep_seconds": SLEEP_SECONDS,
        "reference_items": [spec["item_id"] for spec in REFERENCE_ITEMS],
        "reconnaissance_readings": [dict(r) for r in RECONNAISSANCE_READINGS],
        "entries": entries,
        "notes": [
            "HN Algolia search is non-exhaustive: exhaustiveNbHits false means the count is a lead, not a total.",
            "Public HN comment text only; no profiles, no e-mails, no personal data beyond the public author handle.",
            "Non-exhaustive counts drift between requests: during reconnaissance (2026-12-24T02:50Z..04:20Z) these queries returned nbHits 49 at least once; the locked fetch saw 43/48/50 for the same queries, so 49 is recorded in reconnaissance_readings and not claimed as a locked page.",
        ],
    }
    with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8") as handle:
        json.dump(manifest, handle, indent=2, sort_keys=True, ensure_ascii=False)
        handle.write("\n")
    return manifest


def _try_json(body):
    try:
        return json.loads(body.decode("utf-8"))
    except Exception:
        return None


def main(argv=None):
    parser = argparse.ArgumentParser(prog="fetch.py", description="Taste RSI T05 ONLINE fetch of the locked HN Algolia snapshot")
    parser.add_argument("--out", required=True, help="snapshot directory to write (raw/ + manifest.json)")
    args = parser.parse_args(argv)
    manifest = fetch_all(args.out)
    failed = [e["id"] for e in manifest["entries"] if e.get("error")]
    for entry in manifest["entries"]:
        extra = ""
        if entry["kind"] == "search":
            page = entry.get("pagination", {})
            extra = " nbHits=%s nbPages=%s exhaustiveNbHits=%s" % (
                page.get("nbHits"), page.get("nbPages"), page.get("exhaustiveNbHits"))
        print("%s http=%s bytes=%d%s" % (entry["id"], entry["http_status"], entry["bytes"], extra))
    print("taste-fatigue-fetch ok entries=%d failed=%d as_of=%s" % (len(manifest["entries"]), len(failed), manifest["as_of"]))
    return 0 if not failed else 1


if __name__ == "__main__":
    raise SystemExit(main())
