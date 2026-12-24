#!/usr/bin/env python3
"""Taste RSI T02 (#142): Chrome Status + GitHub Search dual-source historical replay.

Two separate modes so offline replay never touches the network:

  python3 -B experiments/taste/history.py fetch  --out experiments/taste/snapshots/2026-12-23
      Online. Downloads the two Chrome Status endpoints and six GitHub Search queries,
      writes the locked snapshot (raw/ responses + manifest.json + expected.json).

  python3 -B experiments/taste/history.py replay --snapshot experiments/taste/snapshots/2026-12-23
      Offline. Reads only the locked snapshot, recomputes the T01 observation records
      (records/), validates them with taste.py, and checks the baseline in expected.json.

  python3 -B experiments/taste/history.py drift --snapshot experiments/taste/snapshots/2026-12-23
      Online, manual. Re-fetches and reports which numbers changed vs the locked snapshot
      without overwriting the locked snapshot. Rate limits and incomplete results are
      reported as unknown, never zero.

Standard library only (urllib.request), Python 3.9 compatible, no third-party packages.
Wall clock is used only by `fetch` and `drift` (fetched_at); `replay` is deterministic.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import statistics
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from datetime import datetime, timezone
from decimal import Decimal

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import taste  # noqa: E402  (T01 offline validator; imported, never re-implemented)

CHROME_CSSPOPULARITY_URL = "https://chromestatus.com/data/csspopularity"
CHROME_TIMELINE_URL = "https://chromestatus.com/data/timeline/csspopularity?bucket_id=508"
GITHUB_SEARCH_URL = "https://api.github.com/search/repositories"
GITHUB_QUERY_TEXT = "glassmorphism in:name,description fork:false"

PROPERTY_NAME = "backdrop-filter"
BUCKET_ID = 508
YEARS = (2024, 2025, 2026)
EXPECTED_NOV_DAYS = 30

MANIFEST_SCHEMA = "harness.taste.history-manifest/v1"
REPORT_SCHEMA = "harness.taste.history-report/v1"
EXPECTED_SCHEMA = "harness.taste.history-expected/v1"
DRIFT_SCHEMA = "harness.taste.history-drift/v1"

USER_AGENT = "harness-taste-t02/1.0 (+https://github.com/Danceiny/harness issue 142)"

DENOM_CHROME = {"unknown": "chrome_status_publishes_day_percentage_only_no_page_load_total_exposed"}
DENOM_GITHUB = {"unknown": "repository_search_has_no_known_universe"}
SAMPLE_CHROME = {"unknown": "chrome_status_day_percentage_has_no_sample_size"}
SAMPLE_GITHUB = {"unknown": "search_total_has_no_sample_size"}

# Politeness: one request per query, pause between calls. GitHub unauthenticated search
# allows 10 requests/minute; Chrome gets a short pause.
SLEEP_CHROME = 1.0
SLEEP_GITHUB = 7.0


class HistoryError(Exception):
    """A named refusal with an assertable code."""

    def __init__(self, code, message):
        super().__init__(message)
        self.code = code
        self.message = message

    def as_dict(self):
        return {"code": self.code, "message": self.message}


# --- URL / source plan ------------------------------------------------------------------------

def github_query(year):
    return "%s created:%d-07-01..%d-11-30" % (GITHUB_QUERY_TEXT, year, year)


def github_url(year):
    query = github_query(year)
    return "%s?q=%s&per_page=1" % (
        GITHUB_SEARCH_URL,
        urllib.parse.quote_plus(query),
    )


def github_created(year):
    return "%d-07-01..%d-11-30" % (year, year)


def source_plan():
    """The fixed list of requests, in fetch order. One request per entry."""
    plan = [
        {"id": "chrome-csspopularity", "kind": "chrome_status_csspopularity",
         "url": CHROME_CSSPOPULARITY_URL, "sleep": SLEEP_CHROME, "year": None},
        {"id": "chrome-timeline-508", "kind": "chrome_status_timeline",
         "url": CHROME_TIMELINE_URL, "sleep": SLEEP_CHROME, "year": None},
    ]
    for year in YEARS:
        plan.append({"id": "github-search-%d-julnov" % year, "kind": "github_search",
                     "url": github_url(year), "sleep": SLEEP_GITHUB, "year": year})
    return plan


# --- HTTP -------------------------------------------------------------------------------------

def _now():
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def urllib_fetcher(url, timeout=30):
    """One GET. Returns {status, headers (lower-case names), body (bytes), error}."""
    request = urllib.request.Request(url, headers={
        "User-Agent": USER_AGENT,
        "Accept": "application/json",
    })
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
        return {"status": exc.code, "headers": headers, "body": body,
                "error": "http_%d" % exc.code}
    except Exception as exc:  # URLError, timeout, connection reset...
        return {"status": 0, "headers": {}, "body": b"",
                "error": "%s: %s" % (type(exc).__name__, exc)}


VERSION_HEADERS = ("etag", "last-modified", "date", "cache-control", "expires",
                   "x-ratelimit-limit", "x-ratelimit-remaining", "x-ratelimit-reset",
                   "x-ratelimit-resource")


def version_of(headers):
    """Response version metadata: only headers that identify the response or quota state.
    Never cookies, never request IDs that could carry user data."""
    out = {}
    for key in VERSION_HEADERS:
        if key in headers:
            out[key] = headers[key]
    return out


def _sha256(body):
    return hashlib.sha256(body).hexdigest()


def _sanitize_github_body(body):
    """Keep total_count and incomplete_results verbatim; drop `items` (repository/owner
    metadata) so the locked snapshot stores aggregate counts only. Returns (bytes, n_items)."""
    try:
        doc = json.loads(body.decode("utf-8"))
    except Exception:
        return body, 0
    if not isinstance(doc, dict):
        return body, 0
    items = doc.get("items")
    count = len(items) if isinstance(items, list) else 0
    if "items" in doc:
        doc = dict(doc)
        doc["items"] = []
        stripped = json.dumps(doc, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
        return stripped, count
    return body, 0


def fetch_snapshot(fetcher=None, sleep=None, now=None, previous=None):
    """Fetch every planned source once. Returns (manifest, raw, notes).

    `previous` is an optional loaded snapshot ({manifest, raw}); when this fetch fails for a
    source, the previous good response is kept and marked stale (never silently dropped).
    """
    fetcher = fetcher or urllib_fetcher
    sleep = sleep if sleep is not None else time.sleep
    now = now or _now
    prev_sources = {}
    if previous:
        prev_sources = {s["id"]: s for s in previous["manifest"].get("sources", [])}
        prev_sources = {k: v for k, v in prev_sources.items() if "raw_path" in v}

    entries = []
    raw = {}
    notes = []
    plan = source_plan()
    for index, item in enumerate(plan):
        if index:
            sleep(item["sleep"])
        fetched_at = now()
        response = fetcher(item["url"])
        status = int(response.get("status") or 0)
        headers = response.get("headers") or {}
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
            "version": version_of(headers),
            "raw_path": raw_path,
        }
        if item["year"] is not None:
            entry["query"] = {"q": GITHUB_QUERY_TEXT, "created": github_created(item["year"]),
                              "per_page": 1}

        if error is not None and item["id"] in prev_sources:
            # Failed fetch keeps the previous snapshot value and marks it stale.
            prev = prev_sources[item["id"]]
            prev_body = previous["raw"].get(item["id"], b"")
            entry.update({
                "http_status": prev.get("http_status", 0),
                "sha256": prev.get("sha256", _sha256(prev_body)),
                "bytes": prev.get("bytes", len(prev_body)),
                "version": prev.get("version", {}),
                "fetched_at": prev.get("fetched_at"),
                "raw_path": prev.get("raw_path", raw_path),
                "stale": True,
                "stale_reason": error,
                "stale_fetch_attempted_at": fetched_at,
                "stale_attempt_http_status": status,
            })
            raw[item["id"]] = prev_body
            notes.append("stale:%s kept previous response (%s)" % (item["id"], error))
            entries.append(entry)
            continue

        if item["id"].startswith("github-search-"):
            body, items_omitted = _sanitize_github_body(body)
            entry["items_omitted"] = items_omitted
            entry["sha256"] = _sha256(body)
            entry["bytes"] = len(body)

        if error is not None:
            entry["error"] = error
        raw[item["id"]] = body
        entries.append(entry)

    manifest = {
        "schema": MANIFEST_SCHEMA,
        "issue": 142,
        "as_of": max(e["fetched_at"] for e in entries if e.get("fetched_at")),
        "protocol_sha256": taste.protocol_sha256(),
        "property_name": PROPERTY_NAME,
        "bucket_id": BUCKET_ID,
        "years": list(YEARS),
        "github_query_text": GITHUB_QUERY_TEXT,
        "sources": entries,
    }
    return manifest, raw, notes


def raw_path_of(source_id):
    return "raw/%s.json.txt" % source_id


def write_snapshot(out_dir, manifest, raw, expected=None):
    raw_dir = os.path.join(out_dir, "raw")
    os.makedirs(raw_dir, exist_ok=True)
    for entry in manifest["sources"]:
        body = raw[entry["id"]]
        rel = entry.get("raw_path") or raw_path_of(entry["id"])
        with open(os.path.join(out_dir, rel), "wb") as handle:
            handle.write(body)
    with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8") as handle:
        json.dump(manifest, handle, indent=2, sort_keys=True, ensure_ascii=False)
        handle.write("\n")
    if expected is not None:
        write_expected(out_dir, expected)


def load_snapshot(snapshot_dir):
    """Read manifest.json + raw responses, verifying every sha256 and byte count."""
    manifest_path = os.path.join(snapshot_dir, "manifest.json")
    if not os.path.isfile(manifest_path):
        raise HistoryError("missing_snapshot", "no manifest.json in %s" % snapshot_dir)
    with open(manifest_path, encoding="utf-8") as handle:
        manifest = json.load(handle)
    if manifest.get("schema") != MANIFEST_SCHEMA:
        raise HistoryError("invalid_manifest", "unexpected manifest schema %r" % manifest.get("schema"))
    raw = {}
    for entry in manifest.get("sources", []):
        rel = entry.get("raw_path") or raw_path_of(entry["id"])
        path = os.path.join(snapshot_dir, rel)
        if not os.path.isfile(path):
            if entry.get("error") or not entry.get("http_status"):
                raw[entry["id"]] = b""
                continue
            raise HistoryError("snapshot_digest_mismatch", "missing raw file %s" % rel)
        with open(path, "rb") as handle:
            body = handle.read()
        if _sha256(body) != entry.get("sha256") or len(body) != entry.get("bytes"):
            raise HistoryError("snapshot_digest_mismatch",
                               "raw %s does not match manifest sha256/bytes" % entry["id"])
        raw[entry["id"]] = body
    return {"dir": snapshot_dir, "manifest": manifest, "raw": raw}


def write_expected(snapshot_dir, expected):
    with open(os.path.join(snapshot_dir, "expected.json"), "w", encoding="utf-8") as handle:
        json.dump(expected, handle, indent=2, sort_keys=True, ensure_ascii=False)
        handle.write("\n")


def load_expected(snapshot_dir):
    path = os.path.join(snapshot_dir, "expected.json")
    if not os.path.isfile(path):
        return None
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


# --- Chrome Status parsing --------------------------------------------------------------------

def _load_json(body):
    if not body:
        return None, "empty_response"
    try:
        return json.loads(body.decode("utf-8")), None
    except Exception as exc:
        return None, "invalid_json: %s" % exc


def _has_number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def check_csspopularity(entry, body):
    """Parse /data/csspopularity for backdrop-filter and verify bucket_id 508.
    Returns {status, property_name, bucket_id, latest_date, latest_day_percentage, raw_day_percentage, reason}."""
    out = {"status": "unknown", "property_name": None, "bucket_id": None,
           "latest_date": None, "latest_day_percentage": None, "raw_day_percentage": None, "reason": None}
    status = int(entry.get("http_status") or 0)
    if status != 200:
        out["reason"] = "http_%d" % status if status else (entry.get("error") or "fetch_failed")
        return out
    doc, err = _load_json(body)
    if err or not isinstance(doc, list):
        out["reason"] = "structure_change: %s" % (err or "csspopularity is not a JSON array")
        return out
    matches = [r for r in doc if isinstance(r, dict) and r.get("property_name") == PROPERTY_NAME]
    if not matches:
        out["reason"] = "property_missing_in_csspopularity: 核对属性名 %s not found" % PROPERTY_NAME
        return out
    row = matches[0]
    out["property_name"] = row.get("property_name")
    out["bucket_id"] = row.get("bucket_id")
    out["latest_date"] = row.get("date")
    out["latest_day_percentage"] = row.get("day_percentage")
    if row.get("bucket_id") != BUCKET_ID:
        out["reason"] = "bucket_id_mismatch: expected %d, got %r" % (BUCKET_ID, row.get("bucket_id"))
        return out
    if not _has_number(row.get("day_percentage")):
        out["reason"] = "structure_change: csspopularity backdrop-filter has no numeric day_percentage"
        return out
    out["status"] = "ok"
    return out


def check_timeline(entry, body, css_check):
    """Verify the bucket 508 timeline is really backdrop-filter and is a well-formed array.
    Returns {status, reason, rows, by_year} where by_year maps year -> list of rows."""
    out = {"status": "unknown", "reason": None, "rows": 0, "by_year": {}}
    status = int(entry.get("http_status") or 0)
    if status != 200:
        out["reason"] = "http_%d" % status if status else (entry.get("error") or "fetch_failed")
        return out
    if css_check.get("status") != "ok":
        out["reason"] = "csspopularity_unverified: %s" % (css_check.get("reason") or "unknown")
        return out
    doc, err = _load_json(body)
    if err or not isinstance(doc, list):
        out["reason"] = "structure_change: %s" % (err or "timeline is not a JSON array")
        return out
    if not doc:
        out["reason"] = "empty_timeline: 0 rows returned for bucket_id %d" % BUCKET_ID
        return out
    out["rows"] = len(doc)
    names = sorted({r.get("property_name") for r in doc if isinstance(r, dict)})
    bad_dict = [i for i, r in enumerate(doc) if not isinstance(r, dict)]
    bad_names = [r.get("property_name") for r in doc if isinstance(r, dict) and r.get("property_name") != PROPERTY_NAME]
    if bad_dict or bad_names:
        got = sorted(set(bad_names))[:3]
        out["reason"] = "property_name_mismatch: 核对属性名 bucket_id %d returned %r, expected %r" % (
            BUCKET_ID, got or names, PROPERTY_NAME)
        return out
    bad_bucket = [r.get("bucket_id") for r in doc if r.get("bucket_id") != BUCKET_ID]
    if bad_bucket:
        out["reason"] = "bucket_id_mismatch: 核对 bucket_id timeline rows carry %r" % (sorted(set(bad_bucket))[:3],)
        return out
    by_year = {}
    structure = {}
    for row in doc:
        date = row.get("date")
        if not isinstance(date, str) or len(date) < 10:
            structure["*"] = "structure_change: row missing date"
            continue
        year_text = date[:4]
        if year_text not in [str(y) for y in YEARS]:
            continue
        if not date.startswith(year_text + "-11-"):
            continue
        year = int(year_text)
        if "day_percentage" not in row:
            structure[year] = "structure_change: missing day_percentage on %s" % date
            continue
        if not _has_number(row.get("day_percentage")):
            structure[year] = "structure_change: non-numeric day_percentage on %s" % date
            continue
        by_year.setdefault(year, []).append(row)
    if "*" in structure:
        out["reason"] = structure["*"]
        return out
    out["by_year"] = by_year
    out["structure"] = structure
    out["status"] = "ok"
    return out


def compute_chrome_year(year, rows, structure_reason):
    """Median of the 30 November daily ratios x 100 for one year.
    Missing days (fewer than 30 dates) -> explicit unknown, never 0."""
    expected_dates = ["%d-11-%02d" % (year, day) for day in range(1, EXPECTED_NOV_DAYS + 1)]
    result = {"year": year, "days_expected": EXPECTED_NOV_DAYS, "days_present": 0,
              "missing_days": [], "value_percent": None, "rounded_2dp": None, "unknown": None,
              "daily": [], "duplicate_days": []}
    if structure_reason:
        result["unknown"] = structure_reason
        result["missing_days"] = expected_dates
        return result
    by_date = {}
    duplicates = []
    for row in rows:
        date = row["date"]
        if date in by_date:
            if by_date[date]["day_percentage"] != row["day_percentage"]:
                duplicates.append(date)
            continue
        by_date[date] = row
    if duplicates:
        result["unknown"] = "duplicate_day_conflict: %s" % ",".join(sorted(duplicates))
        result["duplicate_days"] = sorted(duplicates)
        return result
    present = sorted(by_date)
    result["days_present"] = len(present)
    result["missing_days"] = [d for d in expected_dates if d not in by_date]
    result["daily"] = [[d, by_date[d]["day_percentage"]] for d in present]
    if result["missing_days"]:
        result["unknown"] = "missing_days: %d of %d November days missing (%s); missing days are not zero" % (
            len(result["missing_days"]), EXPECTED_NOV_DAYS, ",".join(result["missing_days"]))
        return result
    if len(present) != EXPECTED_NOV_DAYS:
        result["unknown"] = "missing_days: %d of %d November days present" % (len(present), EXPECTED_NOV_DAYS)
        return result
    out_of_range = [d for d in present if not (0 <= by_date[d]["day_percentage"] <= 1)]
    if out_of_range:
        result["unknown"] = "structure_change: day_percentage outside 0..1 on %s" % ",".join(out_of_range)
        return result
    ratios = sorted(Decimal(repr(by_date[d]["day_percentage"])) for d in present)
    median = (ratios[14] + ratios[15]) / 2
    percent = median * 100
    result["value_percent"] = float(percent)
    result["value_percent_exact"] = str(percent)
    result["rounded_2dp"] = round(float(percent), 2)
    result["median_ratio"] = str(median)
    return result


def parse_github(entry, body):
    """Parse one GitHub Search response; keep total_count and incomplete_results.
    403/429 -> rate_limited, incomplete_results true -> incomplete_results, never 0."""
    out = {"status": "unknown", "total_count": None, "incomplete_results": None,
           "unknown": None, "items_omitted": entry.get("items_omitted", 0)}
    status = int(entry.get("http_status") or 0)
    if status in (403, 429):
        out["unknown"] = "rate_limited: http_%d" % status
        return out
    if status != 200:
        out["unknown"] = "fetch_failed: %s" % ("http_%d" % status if status else (entry.get("error") or "no_response"))
        return out
    doc, err = _load_json(body)
    if err or not isinstance(doc, dict):
        out["unknown"] = "structure_change: %s" % (err or "search response is not a JSON object")
        return out
    total = doc.get("total_count")
    incomplete = doc.get("incomplete_results")
    if not isinstance(total, int) or isinstance(total, bool):
        out["unknown"] = "structure_change: missing integer total_count"
        return out
    if not isinstance(incomplete, bool):
        out["unknown"] = "structure_change: missing boolean incomplete_results"
        return out
    out["total_count"] = total
    out["incomplete_results"] = incomplete
    if incomplete:
        out["unknown"] = "incomplete_results: true (search did not finish; count is not a total)"
        return out
    out["status"] = "ok"
    return out


# --- report -----------------------------------------------------------------------------------

def _entry_map(manifest):
    return {e["id"]: e for e in manifest.get("sources", [])}


def compute_report(manifest, raw):
    """Deterministic report from a locked snapshot (manifest + raw bytes). No network."""
    entries = _entry_map(manifest)
    css_entry = entries.get("chrome-csspopularity") or {}
    tl_entry = entries.get("chrome-timeline-508") or {}

    css_check = check_csspopularity(css_entry, raw.get("chrome-csspopularity", b""))
    tl_check = check_timeline(tl_entry, raw.get("chrome-timeline-508", b""), css_check)

    chrome_years = {}
    for year in YEARS:
        key = str(year)
        if tl_check.get("status") == "ok":
            structure_reason = tl_check.get("structure", {}).get(year)
            years = compute_chrome_year(year, tl_check["by_year"].get(year, []), structure_reason)
        else:
            years = compute_chrome_year(year, [], "timeline_unavailable: %s" % (tl_check.get("reason") or "unknown"))
        chrome_years[key] = years

    cross_check = {"available": False}
    if css_check.get("status") == "ok" and tl_check.get("status") == "ok" and raw.get("chrome-timeline-508"):
        doc, _ = _load_json(raw.get("chrome-timeline-508", b""))
        last_date, last_value = None, None
        for row in doc or []:
            if isinstance(row, dict) and isinstance(row.get("date"), str) and (last_date is None or row["date"] >= last_date):
                last_date, last_value = row["date"], row.get("day_percentage")
        cross_check = {
            "available": True,
            "csspopularity_date": css_check.get("latest_date"),
            "csspopularity_day_percentage": css_check.get("latest_day_percentage"),
            "timeline_last_date": last_date,
            "timeline_last_day_percentage": last_value,
            "date_match": css_check.get("latest_date") == last_date,
            "value_match": css_check.get("latest_day_percentage") == last_value,
        }

    github_years = {}
    for year in YEARS:
        sid = "github-search-%d-julnov" % year
        entry = entries.get(sid) or {}
        parsed = parse_github(entry, raw.get(sid, b""))
        github_years[str(year)] = {
            "source_id": sid,
            "url": entry.get("url") or github_url(year),
            "http_status": entry.get("http_status"),
            "fetched_at": entry.get("fetched_at"),
            "sha256": entry.get("sha256"),
            "stale": bool(entry.get("stale")),
            "q": GITHUB_QUERY_TEXT,
            "created": github_created(year),
            "total_count": parsed["total_count"],
            "incomplete_results": parsed["incomplete_results"],
            "value": parsed["total_count"] if parsed["status"] == "ok" else {"unknown": parsed["unknown"]},
            "unknown": parsed["unknown"],
        }

    sources_summary = []
    for entry in manifest.get("sources", []):
        item = {k: entry.get(k) for k in ("id", "kind", "url", "http_status", "fetched_at", "sha256", "bytes", "version")}
        if entry.get("stale"):
            item["stale"] = True
            item["stale_reason"] = entry.get("stale_reason")
        if entry.get("query"):
            item["query"] = entry["query"]
        if entry.get("error"):
            item["error"] = entry["error"]
        sources_summary.append(item)

    report = {
        "schema": REPORT_SCHEMA,
        "issue": 142,
        "snapshot_as_of": manifest.get("as_of"),
        "protocol_sha256": taste.protocol_sha256(),
        "property": PROPERTY_NAME,
        "bucket_id": BUCKET_ID,
        "field_notes": {
            "chrome_share": {
                "unit": "share_of_page_loads",
                "unit_scale": "percent",
                "meaning": "median of the 30 November daily day_percentage values x 100: share of Chrome page loads (as published by Chrome Status csspopularity) that include the CSS property backdrop-filter",
                "not": ["website share", "user preference", "rendered effect", "adoption", "general public taste"],
                "denominator": DENOM_CHROME,
            },
            "github_count": {
                "unit": "repo_count",
                "unit_scale": "count",
                "meaning": "repositories whose name/description matches glassmorphism TODAY (at collection) and whose created_at falls in Jul 1 - Nov 30 of the year",
                "not": ["adoption", "production usage", "demand", "user preference", "website share"],
                "denominator": DENOM_GITHUB,
                "created_vs_description_today": "created_at is the repository creation time; name/description are matched as they read at collection time, not as they read when the repository was created",
            },
        },
        "sources": sources_summary,
        "chrome": {
            "csspopularity": css_check,
            "timeline": {"status": tl_check.get("status"), "reason": tl_check.get("reason"), "rows": tl_check.get("rows")},
            "cross_check": cross_check,
            "years": chrome_years,
        },
        "github": {"years": github_years},
    }
    report["report_digest"] = taste.canonical_digest(report)
    return report


# --- emit T01 observation records (a valid T01 snapshot directory) ---------------------------

def _instant(date_text, end=False):
    return "%sT%s" % (date_text, "23:59:59Z" if end else "00:00:00Z")


def _json_write(path, doc):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(doc, handle, indent=2, sort_keys=True, ensure_ascii=False)
        handle.write("\n")


def _chrome_source(entry, timeline_ok, collected_at):
    sha = entry.get("sha256") or ("0" * 64)
    return {
        "schema": "harness.taste.source/v1",
        "id": "chrome-status-timeline-508",
        "kind": "chrome_status_timeline",
        "version": sha,
        "endpoint": {
            "url": CHROME_TIMELINE_URL,
            "method": "GET",
            "query": {"bucket_id": BUCKET_ID, "property": PROPERTY_NAME},
            "notes": "property name verified against /data/csspopularity backdrop-filter (bucket_id 508) and every returned row's property_name",
        },
        "authorization_scope": "public_no_auth",
        "rate_limit": {"max_requests": 1, "per_window_seconds": 3600, "min_interval_seconds": 1},
        "cache_freshness": {"max_age_seconds": 86400, "revalidate": True},
        "enabled": True,
        "can_establish": [
            "share of Chrome page loads that include the CSS property backdrop-filter, per day (day_percentage, a ratio of page loads)",
            "median of the 30 November daily ratios per year",
        ],
        "cannot_establish": [
            "user preference",
            "website share",
            "rendered effect",
            "adoption",
            "general public taste",
            "page-load counts (no denominator total is published)",
        ],
        "visibility": "public",
        "provenance": {
            "defined_by": "Taste RSI T02 (#142) locked snapshot 2026-12-23",
            "defined_at": collected_at,
            "synthetic": False,
        },
    }


def _github_source(year, entry, collected_at):
    sha = entry.get("sha256") or ("0" * 64)
    status = int(entry.get("http_status") or 0)
    return {
        "schema": "harness.taste.source/v1",
        "id": "github-search-%d-julnov" % year,
        "kind": "github_search",
        "version": sha,
        "endpoint": {
            "url": GITHUB_SEARCH_URL,
            "method": "GET",
            "query": {"q": GITHUB_QUERY_TEXT, "created": github_created(year), "per_page": 1},
            "notes": "one request per created window; total_count and incomplete_results kept; items dropped",
        },
        "authorization_scope": "public_no_auth",
        "rate_limit": {"max_requests": 10, "per_window_seconds": 60, "min_interval_seconds": 7},
        "cache_freshness": {"max_age_seconds": 3600, "revalidate": True},
        "enabled": status not in (401, 403),
        "can_establish": [
            "total_count of repositories whose name/description matches the query at collection time and whose created_at is in the window",
            "incomplete_results flag of the search response",
        ],
        "cannot_establish": [
            "adoption",
            "production usage",
            "user preference",
            "demand",
            "website share",
            "what the name/description said when the repository was created",
        ],
        "visibility": "public",
        "provenance": {
            "defined_by": "Taste RSI T02 (#142) locked snapshot 2026-12-23",
            "defined_at": collected_at,
            "synthetic": False,
        },
    }


def emit_records(snapshot_dir, manifest, raw, report):
    """Write T01 observation records into <snapshot>/records/ (a valid T01 snapshot directory).
    Returns the T01 snapshot report (validate_snapshot output)."""
    entries = _entry_map(manifest)
    records_dir = os.path.join(snapshot_dir, "records")
    if os.path.isdir(records_dir):
        for root, dirs, names in os.walk(records_dir, topdown=False):
            for name in names:
                os.remove(os.path.join(root, name))
            for name in dirs:
                os.rmdir(os.path.join(root, name))
    os.makedirs(records_dir, exist_ok=True)

    with open(os.path.join(HERE, "styles", "glassmorphism.json"), encoding="utf-8") as handle:
        style = json.load(handle)
    _json_write(os.path.join(records_dir, "styles", "glassmorphism.json"), style)

    tl_entry = entries.get("chrome-timeline-508") or {}
    tl_collected = tl_entry.get("fetched_at") or manifest.get("as_of")
    tl_ok = (report.get("chrome", {}).get("timeline", {}) or {}).get("status") == "ok"
    source_ids = []
    if tl_entry:
        _json_write(os.path.join(records_dir, "sources", "chrome-status-timeline-508.json"),
                    _chrome_source(tl_entry, tl_ok, tl_collected))
        source_ids.append("chrome-status-timeline-508")
    for year in YEARS:
        sid = "github-search-%d-julnov" % year
        entry = entries.get(sid)
        if entry:
            _json_write(os.path.join(records_dir, "sources", "%s.json" % sid),
                        _github_source(year, entry, entry.get("fetched_at") or manifest.get("as_of")))
            source_ids.append(sid)

    as_of = manifest.get("as_of")
    tl_sha = tl_entry.get("sha256") or ("0" * 64)

    for year in YEARS:
        result = report["chrome"]["years"][str(year)]
        payload = {
            "property": PROPERTY_NAME,
            "bucket_id": BUCKET_ID,
            "year": year,
            "month": "november",
            "days_expected": EXPECTED_NOV_DAYS,
            "days_present": result["days_present"],
            "missing_days": result["missing_days"],
            "daily": result["daily"],
            "timeline_response_sha256": tl_sha,
        }
        if result["unknown"]:
            payload["unknown"] = result["unknown"]
            value = {"unknown": result["unknown"]}
        else:
            payload["median_ratio"] = result["median_ratio"]
            payload["median_percent"] = result["value_percent"]
            payload["median_percent_rounded_2dp"] = result["rounded_2dp"]
            value = result["value_percent"]
        obs = {
            "schema": "harness.taste.observation/v1",
            "id": "O-taste-chrome-backdrop-filter-%d-nov" % year,
            "style_id": "glassmorphism",
            "source_id": "chrome-status-timeline-508",
            "source_version": tl_sha,
            "collected_at": tl_collected,
            "event_at": _instant("%d-11-30" % year, end=True),
            "window": {"start": _instant("%d-11-01" % year), "end": _instant("%d-11-30" % year, end=True)},
            "region": "global",
            "unit": "share_of_page_loads",
            "unit_scale": "percent",
            "denominator": DENOM_CHROME,
            "value": value,
            "sample_size": SAMPLE_CHROME,
            "content_digest": taste.canonical_digest(payload),
            "payload": payload,
            "visibility": "public",
            "authorization_scope": "public_no_auth",
            "evidence": {
                "url": CHROME_TIMELINE_URL,
                "query": {"bucket_id": BUCKET_ID, "property": PROPERTY_NAME, "year": year, "month": "november"},
                "response_digest": tl_sha,
                "notes": "median of 30 November daily day_percentage values x 100; missing days are unknown, never zero; not website share and not user preference",
            },
            "synthetic": False,
            "notes": "Chrome Status csspopularity day_percentage = share of page loads that include backdrop-filter; region field: the endpoint publishes no region; Chrome Status csspopularity is a global aggregate",
        }
        _json_write(os.path.join(records_dir, "observations", "%s.json" % obs["id"]), obs)

    for year in YEARS:
        item = report["github"]["years"][str(year)]
        sid = item["source_id"]
        payload = {
            "q": GITHUB_QUERY_TEXT,
            "created": item["created"],
            "per_page": 1,
            "search_response_sha256": item["sha256"],
        }
        if item["unknown"]:
            payload["unknown"] = item["unknown"]
            payload["http_status"] = item["http_status"]
            payload["incomplete_results"] = item["incomplete_results"]
            value = {"unknown": item["unknown"]}
            sample = {"unknown": "search_total_has_no_sample_size"}
        else:
            payload["total_count"] = item["total_count"]
            payload["incomplete_results"] = item["incomplete_results"]
            value = item["total_count"]
            sample = SAMPLE_GITHUB
        obs = {
            "schema": "harness.taste.observation/v1",
            "id": "O-taste-github-glassmorphism-%d-julnov" % year,
            "style_id": "glassmorphism",
            "source_id": sid,
            "source_version": item["sha256"] or ("0" * 64),
            "collected_at": item["fetched_at"] or as_of,
            "event_at": _instant("%d-11-30" % year, end=True),
            "window": {"start": _instant("%d-07-01" % year), "end": _instant("%d-11-30" % year, end=True)},
            "region": "global",
            "unit": "repo_count",
            "unit_scale": "count",
            "denominator": DENOM_GITHUB,
            "value": value,
            "sample_size": sample,
            "content_digest": taste.canonical_digest(payload),
            "payload": payload,
            "visibility": "public",
            "authorization_scope": "public_no_auth",
            "evidence": {
                "url": item["url"],
                "query": {"q": GITHUB_QUERY_TEXT, "created": item["created"], "per_page": 1},
                "response_digest": item["sha256"] or ("0" * 64),
                "notes": "count of repositories matching name/description as searchable today (collection time), created in the Jul 1 - Nov 30 window; not adoption, not quality",
            },
            "synthetic": False,
            "notes": "created_at is the creation time; the name/description match is evaluated on today's text, so a repository created in the window but described later is counted here and one whose description changed is counted by its current text",
        }
        _json_write(os.path.join(records_dir, "observations", "%s.json" % obs["id"]), obs)

    meta = {
        "schema": "harness.taste.snapshot/v1",
        "id": "taste-t02-locked-2026-12-23",
        "as_of": as_of,
        "protocol_sha256": manifest.get("protocol_sha256") or taste.protocol_sha256(),
        "synthetic": False,
        "visibility": "public",
        "description": "Taste RSI T02 (#142) locked snapshot 2026-12-23: Chrome Status csspopularity timeline (backdrop-filter) and GitHub Search aggregate counts; live measurements, not synthetic.",
        "sources": source_ids,
        "styles": ["glassmorphism"],
    }
    _json_write(os.path.join(records_dir, "snapshot.json"), meta)
    return taste.validate_snapshot(records_dir)


# --- expected baseline / replay ---------------------------------------------------------------

ACCEPTANCE = {
    "chrome_rounded_2dp": {"2024": 22.23, "2025": 28.61, "2026": 38.48},
    "github_total_count": {"2024": 371, "2025": 2011, "2026": 4710},
}


def expected_from_report(report):
    """The locked baseline: rounded acceptance numbers plus full-precision values."""
    chrome = {}
    github = {}
    for year in YEARS:
        key = str(year)
        c = report["chrome"]["years"][key]
        chrome[key] = {
            "days_present": c["days_present"],
            "rounded_2dp": c.get("rounded_2dp"),
            "value_percent": c.get("value_percent"),
            "value_percent_exact": c.get("value_percent_exact"),
            "median_ratio": c.get("median_ratio"),
            "unknown": c.get("unknown"),
        }
        g = report["github"]["years"][key]
        github[key] = {
            "total_count": g["total_count"],
            "incomplete_results": g["incomplete_results"],
            "value": g["value"],
            "unknown": g["unknown"],
            "created": g["created"],
            "q": g["q"],
        }
    return {
        "schema": EXPECTED_SCHEMA,
        "issue": 142,
        "as_of": report["snapshot_as_of"],
        "protocol_sha256": report["protocol_sha256"],
        "acceptance_2026_12_23": ACCEPTANCE,
        "chrome": chrome,
        "github": github,
    }


def compare_expected(expected, report):
    """Return a list of differences between the locked baseline and a report ([] = match)."""
    diffs = []
    for year in YEARS:
        key = str(year)
        want = expected["chrome"][key]
        got = report["chrome"]["years"][key]
        for field, got_value in (
            ("rounded_2dp", got.get("rounded_2dp")),
            ("value_percent", got.get("value_percent")),
            ("value_percent_exact", got.get("value_percent_exact")),
            ("days_present", got.get("days_present")),
            ("unknown", got.get("unknown")),
        ):
            if want.get(field) != got_value:
                diffs.append("chrome.%s.%s: locked %r != replayed %r" % (key, field, want.get(field), got_value))
        gwant = expected["github"][key]
        ggot = report["github"]["years"][key]
        for field in ("total_count", "incomplete_results", "value", "unknown"):
            if gwant.get(field) != ggot.get(field):
                diffs.append("github.%s.%s: locked %r != replayed %r" % (key, field, gwant.get(field), ggot.get(field)))
    return diffs


def compare_acceptance(report):
    """Compare against the coordinator's 2026-12-23 acceptance reading (22.23/28.61/38.48 and
    371/2011/4710). Drift is reported separately and never blocks the locked-snapshot replay."""
    drift = {"chrome": {}, "github": {}}
    for year, rounded in sorted(ACCEPTANCE["chrome_rounded_2dp"].items()):
        got = report["chrome"]["years"][year].get("rounded_2dp")
        drift["chrome"][year] = {"acceptance": rounded, "locked": got, "match": got == rounded}
    for year, count in sorted(ACCEPTANCE["github_total_count"].items()):
        got = report["github"]["years"][year].get("total_count")
        drift["github"][year] = {"acceptance": count, "locked": got, "match": got == count,
                                 "delta": (got - count) if isinstance(got, int) else None}
    return drift


def replay(snapshot_dir, out_dir=None):
    """Offline: validate raw digests, recompute report + T01 records, check baseline + stability."""
    snap = load_snapshot(snapshot_dir)
    manifest, raw = snap["manifest"], snap["raw"]
    report = compute_report(manifest, raw)

    target = out_dir if out_dir is not None else snapshot_dir
    records_dir = os.path.join(target, "records")
    t01_report = emit_records(target, manifest, raw, report)
    t01_again = taste.validate_snapshot(records_dir)
    if t01_report["digest"] != t01_again["digest"]:
        raise HistoryError("replay_unstable", "T01 snapshot digest changed between two replays")
    t01_replay = taste.replay_snapshot(records_dir)

    expected = load_expected(snapshot_dir)
    diffs = compare_expected(expected, report) if expected else ["expected.json missing"]
    if diffs:
        raise HistoryError("baseline_mismatch", "; ".join(diffs))

    report_path = os.path.join(target, "report.json")
    with open(report_path, "w", encoding="utf-8") as handle:
        json.dump(report, handle, indent=2, sort_keys=True, ensure_ascii=False)
        handle.write("\n")

    return {
        "ok": not diffs,
        "snapshot": snapshot_dir,
        "as_of": manifest.get("as_of"),
        "report_digest": report["report_digest"],
        "records_digest": t01_report["digest"],
        "records_digest_short": t01_report["digest"][:12],
        "t01_records": t01_report["records"],
        "t01_result": t01_replay.get("result"),
        "chrome_rounded_2dp": {str(y): report["chrome"]["years"][str(y)].get("rounded_2dp") for y in YEARS},
        "github_total_count": {str(y): report["github"]["years"][str(y)].get("total_count") for y in YEARS},
        "diffs": diffs,
        "acceptance": compare_acceptance(report),
    }


# --- drift (online, never overwrites the locked snapshot) -------------------------------------

def drift(snapshot_dir, fetcher=None, sleep=None, now=None):
    """Re-fetch and compare against the locked snapshot. Reports changes, never overwrites."""
    snap = load_snapshot(snapshot_dir)
    locked = compute_report(snap["manifest"], snap["raw"])
    live_manifest, live_raw, notes = fetch_snapshot(fetcher=fetcher, sleep=sleep, now=now)
    live = compute_report(live_manifest, live_raw)
    changes = {"chrome": {}, "github": {}}
    any_change = False
    for year in YEARS:
        key = str(year)
        old = locked["chrome"]["years"][key]
        new = live["chrome"]["years"][key]
        item = {
            "locked_rounded_2dp": old.get("rounded_2dp"),
            "live_rounded_2dp": new.get("rounded_2dp"),
            "locked_days_present": old["days_present"],
            "live_days_present": new["days_present"],
            "live_unknown": new.get("unknown"),
            "changed": (old.get("rounded_2dp") != new.get("rounded_2dp")) or bool(new.get("unknown")),
        }
        if item["changed"]:
            any_change = True
        changes["chrome"][key] = item
        g_old = locked["github"]["years"][key]
        g_new = live["github"]["years"][key]
        g_item = {
            "locked_total_count": g_old["total_count"],
            "live_total_count": g_new["total_count"],
            "live_unknown": g_new["unknown"],
            "live_incomplete_results": g_new["incomplete_results"],
            "changed": g_old["total_count"] != g_new["total_count"] or bool(g_new["unknown"]),
        }
        if g_item["changed"]:
            any_change = True
        changes["github"][key] = g_item
    return {
        "schema": DRIFT_SCHEMA,
        "issue": 142,
        "snapshot": snapshot_dir,
        "locked_as_of": snap["manifest"].get("as_of"),
        "live_as_of": live_manifest.get("as_of"),
        "changed": any_change,
        "changes": changes,
        "notes": notes,
        "locked_snapshot_untouched": True,
        "live_report_digest": live["report_digest"],
    }


# --- commands ---------------------------------------------------------------------------------

def cmd_fetch(args):
    fetcher = None
    if getattr(args, "offline_fixture", None):
        raise HistoryError("usage", "fetch is online only; use toggles via the Python API in tests")
    out_dir = args.out
    manifest, raw, notes = fetch_snapshot(fetcher=fetcher)
    report = compute_report(manifest, raw)
    expected = expected_from_report(report)
    write_snapshot(out_dir, manifest, raw, expected=expected)
    t01_report = emit_records(out_dir, manifest, raw, report)
    with open(os.path.join(out_dir, "report.json"), "w", encoding="utf-8") as handle:
        json.dump(report, handle, indent=2, sort_keys=True, ensure_ascii=False)
        handle.write("\n")
    summary = {
        "ok": True,
        "out": out_dir,
        "as_of": manifest.get("as_of"),
        "report_digest": report["report_digest"],
        "records_digest": t01_report["digest"],
        "chrome_rounded_2dp": {str(y): report["chrome"]["years"][str(y)].get("rounded_2dp") for y in YEARS},
        "github_total_count": {str(y): report["github"]["years"][str(y)].get("total_count") for y in YEARS},
        "acceptance": compare_acceptance(report),
        "notes": notes,
    }
    print(json.dumps(summary, indent=2, sort_keys=True, ensure_ascii=False))
    return 0


def cmd_replay(args):
    try:
        result = replay(args.snapshot, out_dir=args.out)
    except taste.TasteError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1
    except HistoryError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1
    print(json.dumps(result, indent=2, sort_keys=True, ensure_ascii=False))
    return 0 if result.get("ok") else 1


def cmd_drift(args):
    try:
        result = drift(args.snapshot)
    except HistoryError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1
    print(json.dumps(result, indent=2, sort_keys=True, ensure_ascii=False))
    return 0


def build_parser():
    parser = argparse.ArgumentParser(prog="history.py", description="Taste RSI T02 (#142) dual-source history replay")
    sub = parser.add_subparsers(dest="command")
    p_fetch = sub.add_parser("fetch", help="ONLINE: fetch Chrome + GitHub, write the locked snapshot")
    p_fetch.add_argument("--out", required=True)
    p_fetch.set_defaults(func=cmd_fetch)
    p_replay = sub.add_parser("replay", help="OFFLINE: recompute report + T01 records from the locked snapshot")
    p_replay.add_argument("--snapshot", required=True)
    p_replay.add_argument("--out", default=None, help="target dir (default: the snapshot dir itself)")
    p_replay.set_defaults(func=cmd_replay)
    p_drift = sub.add_parser("drift", help="ONLINE: re-fetch and report drift vs the locked snapshot (never overwrites)")
    p_drift.add_argument("--snapshot", required=True)
    p_drift.set_defaults(func=cmd_drift)
    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    if not getattr(args, "func", None):
        parser.print_help()
        return 2
    try:
        return args.func(args)
    except HistoryError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
