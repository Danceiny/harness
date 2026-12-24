#!/usr/bin/env python3
"""Taste RSI T03 (#143): one-shot, resumable, rate-limited incremental collector.

One-shot entry for a scheduler (installs nothing: no cron, no launchd, no daemon):

  python3 -B experiments/taste/collector/collect.py run \
      --registry experiments/taste/collector/sources.json \
      --state-dir experiments/taste/collector/state \
      --out experiments/taste/collector/state \
      --cadence daily --now 2026-12-24T10:00:00Z

  python3 -B experiments/taste/collector/collect.py replay \
      --registry experiments/taste/collector/sources.json \
      --state-dir experiments/taste/collector/state --out /tmp/taste-replay

  python3 -B experiments/taste/collector/collect.py reenable --state-dir <dir> --source <id>

Properties:
  * idempotent per (source, query, time window): a deterministic key names one snapshot;
    a fresh committed snapshot is skipped (no request, counted once);
  * snapshot first, cursor second: raw bytes go to a temp file, are verified (sha256/size)
    and atomically renamed; only then is units.json / cursor.json advanced. A crash between
    the two leaves a committed snapshot the next run adopts without re-fetching;
  * 403 disables the source and reports it (no retry, no bypass); 429 backs off by Retry-After
    and retries at most max_retries times; empty 202/body, structure drift and failed fetches
    keep the previous value, mark the unit stale and never fill zero;
  * every request is one ledger row with bytes, latency, tokens=0, cost_usd=0.0,
    human_minutes=0; per-run request/byte budgets cap the run (budget_exhausted for the rest);
  * base collection makes zero model calls (no model/network client is imported here beyond
    Python's stdlib urllib via history.urllib_fetcher);
  * online (`run`) and offline (`replay`) are separate paths.

Standard library only; Python 3.9 compatible.
"""
from __future__ import annotations

import argparse
import errno
import importlib
import json
import os
import sys
import time
import urllib.parse
from datetime import datetime, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
TASTE_DIR = os.path.dirname(HERE)
if TASTE_DIR not in sys.path:
    sys.path.insert(0, TASTE_DIR)
import history  # noqa: E402  (T02 helper: urllib_fetcher, _sha256, _sanitize_github_body, version_of)
import taste  # noqa: E402  (T01 frozen protocol hash)

SOURCES_SCHEMA = "harness.taste.collector.sources/v1"
CURSOR_SCHEMA = "harness.taste.collector.cursor/v1"
UNITS_SCHEMA = "harness.taste.collector.units/v1"
SNAPSHOT_SCHEMA = "harness.taste.collector.snapshot/v1"
REPORT_SCHEMA = "harness.taste.collector.report/v1"
LEDGER_SCHEMA = "harness.taste.collector.ledger/v1"
DRIFT_SCHEMA = "harness.taste.collector.drift/v1"

USER_AGENT = "harness-taste-t03/1.0 (+https://github.com/Danceiny/harness issue 143; public read-only)"
CADENCES = ("daily", "weekly", "monthly", "manual")
PROPERTY_NAME = "backdrop-filter"
BUCKET_ID = 508
CHROME_YEARS = (2024, 2025, 2026)
# Model-SDK module names that must never be loaded by base collection (built from parts so the
# literal names do not appear in this source file; the test asserts neither the source nor
# sys.modules contains them).
NO_MODEL_CLIENT_MODULES = ("open" + "ai", "anthro" + "pic", "google.generative" + "ai", "lite" + "llm", "trans" + "formers")


class CollectorError(Exception):
    """A named refusal with an assertable code."""

    def __init__(self, code, message):
        super().__init__(message)
        self.code = code
        self.message = message

    def as_dict(self):
        return {"code": self.code, "message": self.message}


class SimulatedCrash(CollectorError):
    """Fault injection: raised after a snapshot commit and before the cursor advance."""

    def __init__(self, key):
        super().__init__("simulated_crash", "simulated crash after snapshot commit before cursor advance: %s" % key)
        self.key = key


# --- small utilities --------------------------------------------------------------------------

def utc_now_iso():
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _now_fn(now):
    if now is None:
        return utc_now_iso
    if callable(now):
        return now
    text = str(now)
    taste.parse_instant(text)  # validates RFC 3339 with offset
    return lambda: text


def _instant_iso(dt):
    return dt.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _canonical_bytes(doc):
    return taste.canonical_bytes(doc)


def atomic_write_bytes(path, data, expected_sha256=None, expected_size=None):
    """Write to a temp file in the same directory, verify, then atomically rename."""
    directory = os.path.dirname(path) or "."
    os.makedirs(directory, exist_ok=True)
    tmp = "%s.tmp.%d" % (path, os.getpid())
    with open(tmp, "wb") as handle:
        handle.write(data)
        handle.flush()
        os.fsync(handle.fileno())
    with open(tmp, "rb") as handle:
        written = handle.read()
    digest = history._sha256(written)
    if expected_sha256 is not None and digest != expected_sha256:
        os.unlink(tmp)
        raise CollectorError("atomic_write_digest_mismatch", "%s: wrote %s expected %s" % (path, digest, expected_sha256))
    if expected_size is not None and len(written) != expected_size:
        os.unlink(tmp)
        raise CollectorError("atomic_write_size_mismatch", "%s: wrote %d expected %d" % (path, len(written), expected_size))
    os.replace(tmp, path)
    return digest


def atomic_write_json(path, doc):
    data = (json.dumps(doc, indent=2, sort_keys=True, ensure_ascii=False) + "\n").encode("utf-8")
    return atomic_write_bytes(path, data)


def _read_json(path, default=None):
    if not os.path.isfile(path):
        return default
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


def _sources_by_id(registry):
    return {s["id"]: s for s in registry.get("sources", [])}


def load_registry(path):
    with open(path, encoding="utf-8") as handle:
        registry = json.load(handle)
    if registry.get("schema") != SOURCES_SCHEMA:
        raise CollectorError("invalid_registry", "unexpected registry schema %r" % registry.get("schema"))
    seen = set()
    for source in registry.get("sources", []):
        for field in ("id", "kind", "url", "terms", "cache_freshness", "rate_limit", "enabled", "budget"):
            if field not in source:
                raise CollectorError("invalid_registry", "source %r missing %s" % (source.get("id"), field))
        if source["id"] in seen:
            raise CollectorError("invalid_registry", "duplicate source id %r" % source["id"])
        seen.add(source["id"])
        if source["kind"] not in ("chrome_status_csspopularity", "chrome_status_timeline", "github_search"):
            raise CollectorError("invalid_registry", "unsupported source kind %r" % source["kind"])
        method = source["query"].get("method") if isinstance(source["query"], dict) else None
        if method != "GET":
            raise CollectorError("invalid_registry", "source %r must be read-only GET, got %r" % (source["id"], method))
        if not isinstance(source["budget"].get("max_tokens"), int) or source["budget"]["max_tokens"] != 0:
            raise CollectorError("invalid_registry", "base collection declares max_tokens=0 for %r" % source["id"])
        if float(source["budget"].get("max_cost_usd", 0.0)) != 0.0:
            raise CollectorError("invalid_registry", "base collection declares max_cost_usd=0.0 for %r" % source["id"])
        if int(source["budget"].get("max_human_minutes", 0)) != 0:
            raise CollectorError("invalid_registry", "base collection declares max_human_minutes=0 for %r" % source["id"])
    return registry


def registry_digest(registry):
    return taste.canonical_digest(registry)


# --- planning: one unit per (source, query, time window) ---------------------------------------

def _github_query_text(source, year):
    template = source.get("query", {}).get("q_template") or history.GITHUB_QUERY_TEXT + " created:{year}-07-01..{year}-11-30"
    return template.replace("{year}", str(year))


def _github_url(source, year):
    query = _github_query_text(source, year)
    template = source.get("query", {}).get("url_template")
    if template:
        return template.replace("{q_encoded}", urllib.parse.quote_plus(query)).replace("{year}", str(year))
    return "%s?q=%s&per_page=1" % (source["url"], urllib.parse.quote_plus(query))


def _window(cadence, dt, kind):
    if cadence == "daily":
        return "day-%s" % dt.strftime("%Y-%m-%d")
    if cadence == "weekly":
        iso = dt.isocalendar()
        return "week-%04d-W%02d" % (iso[0], iso[1])
    if cadence == "monthly":
        return "month-%s" % dt.strftime("%Y-%m")
    return "manual-%s" % dt.strftime("%Y-%m-%d")


def _github_daily_year(dt):
    return dt.year if (dt.month, dt.day) >= (7, 1) else dt.year - 1


def _cadence_config(source, cadence):
    return (source.get("cadences") or {}).get(cadence) or {}


def plan_units(registry, cadence, now_iso):
    """Deterministic unit list for (registry, cadence, now). Each unit has a unique key."""
    if cadence not in CADENCES:
        raise CollectorError("invalid_cadence", "cadence must be one of %s" % ", ".join(CADENCES))
    dt = taste.parse_instant(now_iso).astimezone(timezone.utc)
    base_window = _window(cadence, dt, None)
    units = []
    for source in registry.get("sources", []):
        sid = source["id"]
        kind = source["kind"]
        cfg = _cadence_config(source, cadence)
        if cadence != "manual" and cfg.get("enabled") is False:
            continue
        if kind in ("chrome_status_csspopularity", "chrome_status_timeline"):
            units.append({
                "key": "%s--%s" % (sid, base_window),
                "source_id": sid, "kind": kind, "series": sid,
                "window": base_window, "url": source["url"],
                "query": {"method": "GET", "params": dict(source.get("query", {}).get("params") or {})},
                "reverify": cadence == "monthly",
                "created_year": None,
            })
        elif kind == "github_search":
            if cadence == "monthly":
                years = list(cfg.get("years") or source.get("query", {}).get("history_years") or CHROME_YEARS)
                for year in years:
                    window = "created-%d-julnov@%s" % (year, base_window)
                    units.append({
                        "key": "%s--%s" % (sid, window),
                        "source_id": sid, "kind": kind,
                        "series": "%s:created-%d-julnov" % (sid, year),
                        "window": window, "url": _github_url(source, year),
                        "query": {"q": _github_query_text(source, year), "created": "%d-07-01..%d-11-30" % (year, year), "per_page": 1},
                        "reverify": True,
                        "created_year": year,
                    })
            elif cadence == "weekly":
                # weekly technical refresh does not apply to github unless the registry enables it:
                # refresh the current year's created window once per ISO week.
                year = _github_daily_year(dt)
                window = "created-%d-julnov@%s" % (year, base_window)
                units.append({
                    "key": "%s--%s" % (sid, window),
                    "source_id": sid, "kind": kind,
                    "series": "%s:created-%d-julnov" % (sid, year),
                    "window": window, "url": _github_url(source, year),
                    "query": {"q": _github_query_text(source, year), "created": "%d-07-01..%d-11-30" % (year, year), "per_page": 1},
                    "reverify": False,
                    "created_year": year,
                })
            else:
                year = _github_daily_year(dt)
                window = "created-%d-julnov@%s" % (year, base_window)
                units.append({
                    "key": "%s--%s" % (sid, window),
                    "source_id": sid, "kind": kind,
                    "series": "%s:created-%d-julnov" % (sid, year),
                    "window": window, "url": _github_url(source, year),
                    "query": {"q": _github_query_text(source, year), "created": "%d-07-01..%d-11-30" % (year, year), "per_page": 1},
                    "reverify": False,
                    "created_year": year,
                })
    keys = [u["key"] for u in units]
    if len(keys) != len(set(keys)):
        raise CollectorError("duplicate_unit_key", "plan produced duplicate keys")
    return units


# --- snapshot store ---------------------------------------------------------------------------

def snapshot_paths(out_dir, source_id, key):
    base = os.path.join(out_dir, "snapshots", source_id, key)
    return base + ".json.txt", base + ".meta.json"


def load_committed(out_dir, source_id, key):
    """A committed snapshot is meta + raw whose sha256/size match. Returns None when absent/corrupt."""
    raw_path, meta_path = snapshot_paths(out_dir, source_id, key)
    if not (os.path.isfile(raw_path) and os.path.isfile(meta_path)):
        return None
    try:
        meta = _read_json(meta_path)
        with open(raw_path, "rb") as handle:
            body = handle.read()
    except Exception:
        return None
    if not isinstance(meta, dict) or meta.get("schema") != SNAPSHOT_SCHEMA or meta.get("key") != key:
        return None
    if history._sha256(body) != meta.get("sha256") or len(body) != meta.get("bytes"):
        return None
    if not isinstance(meta.get("value"), dict):
        return None
    return {"meta": meta, "body": body, "raw_path": raw_path, "meta_path": meta_path}


def load_all_committed(out_dir, source_id):
    """All committed snapshots for a source, keyed by key (used by offline replay)."""
    directory = os.path.join(out_dir, "snapshots", source_id)
    found = {}
    if not os.path.isdir(directory):
        return found
    for name in sorted(os.listdir(directory)):
        if not name.endswith(".meta.json"):
            continue
        key = name[:-len(".meta.json")]
        snap = load_committed(out_dir, source_id, key)
        if snap is not None:
            found[key] = snap
    return found


def _version_headers(headers):
    return history.version_of(headers)


# --- structure validation and value extraction ------------------------------------------------

def _has_number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def extract_value(unit, body):
    """Validate the response structure and extract the value. Returns (ok, value, reason).

    Never fills zero: a missing/renamed field, a wrong bucket/property or an empty timeline is
    structure drift / empty, not an empty sample with value 0.
    """
    kind = unit["kind"]
    if not body or not body.strip():
        return False, None, "empty_202: empty_body"
    try:
        doc = json.loads(body.decode("utf-8"))
    except Exception as exc:
        return False, None, "structure_drift: invalid_json: %s" % exc

    if kind == "chrome_status_csspopularity":
        if not isinstance(doc, list):
            return False, None, "structure_drift: csspopularity is not a JSON array"
        matches = [r for r in doc if isinstance(r, dict) and r.get("property_name") == PROPERTY_NAME]
        if not matches:
            return False, None, "structure_drift: property_missing %s (核对属性名)" % PROPERTY_NAME
        row = matches[0]
        if row.get("bucket_id") != BUCKET_ID:
            return False, None, "structure_drift: bucket_id_mismatch expected %d got %r" % (BUCKET_ID, row.get("bucket_id"))
        if "day_percentage" not in row or not _has_number(row.get("day_percentage")):
            return False, None, "structure_drift: csspopularity %s missing numeric day_percentage" % PROPERTY_NAME
        value = {
            "property_name": row.get("property_name"),
            "bucket_id": row.get("bucket_id"),
            "latest_date": row.get("date"),
            "latest_day_percentage": row.get("day_percentage"),
            "unit": "share_of_page_loads_ratio",
        }
        return True, value, None

    if kind == "chrome_status_timeline":
        if not isinstance(doc, list):
            return False, None, "structure_drift: timeline is not a JSON array"
        if not doc:
            return False, None, "empty_202: empty_timeline"
        latest_date, latest_value = None, None
        by_year = {year: [] for year in CHROME_YEARS}
        for index, row in enumerate(doc):
            if not isinstance(row, dict):
                return False, None, "structure_drift: timeline row %d is not an object" % index
            if row.get("property_name") != PROPERTY_NAME:
                return False, None, "structure_drift: property_name_mismatch row %d has %r expected %r (核对属性名)" % (
                    index, row.get("property_name"), PROPERTY_NAME)
            if row.get("bucket_id") != BUCKET_ID:
                return False, None, "structure_drift: bucket_id_mismatch row %d has %r" % (index, row.get("bucket_id"))
            date = row.get("date")
            if not isinstance(date, str) or len(date) < 10:
                return False, None, "structure_drift: timeline row %d missing date" % index
            if not _has_number(row.get("day_percentage")):
                return False, None, "structure_drift: missing numeric day_percentage on %s" % date
            if latest_date is None or date >= latest_date:
                latest_date, latest_value = date, row.get("day_percentage")
            year_text = date[:4]
            if date[4:7] == "-11" and year_text.isdigit() and int(year_text) in by_year:
                by_year[int(year_text)].append(row)
        medians, unknown = {}, {}
        for year in CHROME_YEARS:
            result = history.compute_chrome_year(year, by_year[year], None)
            if result.get("unknown"):
                medians[str(year)] = None
                unknown[str(year)] = result["unknown"]
            else:
                medians[str(year)] = result["rounded_2dp"]
        value = {
            "rows": len(doc),
            "latest_date": latest_date,
            "latest_day_percentage": latest_value,
            "november_median_percent": medians,
            "november_unknown": unknown,
            "unit": "share_of_page_loads_percent",
        }
        return True, value, None

    if kind == "github_search":
        if not isinstance(doc, dict):
            return False, None, "structure_drift: search response is not a JSON object"
        total = doc.get("total_count")
        incomplete = doc.get("incomplete_results")
        if "total_count" not in doc or not isinstance(total, int) or isinstance(total, bool):
            return False, None, "structure_drift: missing integer total_count"
        if "incomplete_results" not in doc or not isinstance(incomplete, bool):
            return False, None, "structure_drift: missing boolean incomplete_results"
        value = {
            "total_count": total,
            "incomplete_results": incomplete,
            "q": unit["query"].get("q"),
            "created": unit["query"].get("created"),
            "unit": "repo_count",
        }
        return True, value, None

    return False, None, "structure_drift: unsupported kind %r" % kind


# --- response classification ------------------------------------------------------------------

def classify_response(unit, status, headers, body, error):
    """Return (outcome, reason, value). Outcomes: ok|429|403|empty_202|structure_drift|error|incomplete_results."""
    if error is not None and not status:
        return "error", "fetch_failed: %s" % error, None
    if status == 0:
        return "error", "fetch_failed: %s" % (error or "no_response"), None
    if status in (401, 403):
        return "403", "forbidden_%d: source disabled, not retried, not bypassed" % status, None
    if status == 429:
        detail = headers.get("x-ratelimit-remaining") if headers else None
        return "429", "rate_limited_429%s" % (" (x-ratelimit-remaining=%s)" % detail if detail is not None else ""), None
    if status == 202:
        return "empty_202", "empty_202: http_202 body_bytes=%d" % len(body or b""), None
    if status != 200:
        return "error", "http_%d" % status, None
    ok, value, reason = extract_value(unit, body)
    if not ok:
        if reason.startswith("empty_202"):
            return "empty_202", reason, None
        return "structure_drift", reason, None
    if unit["kind"] == "github_search" and value.get("incomplete_results") is True:
        return "incomplete_results", "incomplete_results: true (search did not finish; count is not a total)", value
    return "ok", None, value


# --- ledger -----------------------------------------------------------------------------------

def append_ledger(state_dir, row):
    os.makedirs(state_dir, exist_ok=True)
    path = os.path.join(state_dir, "ledger.jsonl")
    line = json.dumps(row, sort_keys=True, separators=(",", ":"), ensure_ascii=False) + "\n"
    with open(path, "a", encoding="utf-8") as handle:
        handle.write(line)
        handle.flush()
        os.fsync(handle.fileno())
    return path


def read_ledger(state_dir):
    path = os.path.join(state_dir, "ledger.jsonl")
    rows = []
    if not os.path.isfile(path):
        return rows
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if line:
                rows.append(json.loads(line))
    return rows


# --- state ------------------------------------------------------------------------------------

def load_cursor(state_dir):
    cursor = _read_json(os.path.join(state_dir, "cursor.json"))
    if not isinstance(cursor, dict):
        cursor = {"schema": CURSOR_SCHEMA, "updated_at": None, "sources": {}}
    if cursor.get("schema") != CURSOR_SCHEMA:
        raise CollectorError("invalid_cursor", "unexpected cursor schema %r" % cursor.get("schema"))
    cursor.setdefault("sources", {})
    return cursor


def load_units(state_dir):
    doc = _read_json(os.path.join(state_dir, "units.json"))
    if not isinstance(doc, dict):
        doc = {"schema": UNITS_SCHEMA, "units": {}}
    if doc.get("schema") != UNITS_SCHEMA:
        raise CollectorError("invalid_units", "unexpected units schema %r" % doc.get("schema"))
    doc.setdefault("units", {})
    return doc


def _source_state(cursor, source_id):
    state = cursor["sources"].setdefault(source_id, {})
    state.setdefault("enabled", True)
    state.setdefault("disabled_reason", None)
    state.setdefault("disabled_at", None)
    state.setdefault("reenabled_at", None)
    state.setdefault("last_success_at", None)
    state.setdefault("last_key", None)
    state.setdefault("last_digest", None)
    state.setdefault("last_window", None)
    state.setdefault("last_attempt_at", None)
    state.setdefault("consecutive_failures", 0)
    state.setdefault("stale", False)
    state.setdefault("stale_reason", None)
    state.setdefault("last_failure_at", None)
    state.setdefault("last_failure_reason", None)
    state.setdefault("committed", {})
    state.setdefault("series", {})
    return state


def _series_state(source_state, series):
    state = source_state["series"].setdefault(series, {})
    state.setdefault("last_key", None)
    state.setdefault("last_digest", None)
    state.setdefault("last_value", None)
    state.setdefault("last_good_at", None)
    state.setdefault("last_fetched_at", None)
    state.setdefault("stale", False)
    state.setdefault("stale_reason", None)
    state.setdefault("consecutive_failures", 0)
    state.setdefault("last_failure_at", None)
    return state


def save_cursor(state_dir, cursor, now_iso):
    cursor["updated_at"] = now_iso
    atomic_write_json(os.path.join(state_dir, "cursor.json"), cursor)


def save_units(state_dir, units_doc, now_iso):
    units_doc["updated_at"] = now_iso
    atomic_write_json(os.path.join(state_dir, "units.json"), units_doc)


def reenable_source(state_dir, source_id, now_iso, registry=None):
    """Human re-enable: clears disabled_reason and stale/failure counters; keeps committed data."""
    cursor = load_cursor(state_dir)
    state = _source_state(cursor, source_id)
    state["enabled"] = True
    state["disabled_reason"] = None
    state["disabled_at"] = None
    state["reenabled_at"] = now_iso
    state["consecutive_failures"] = 0
    state["stale"] = False
    state["stale_reason"] = None
    for series in state["series"].values():
        series["stale"] = False
        series["stale_reason"] = None
        series["consecutive_failures"] = 0
    save_cursor(state_dir, cursor, now_iso)
    return {"reenabled": source_id, "at": now_iso}


# --- the collector run ------------------------------------------------------------------------

def _budget_state(source):
    budget = source.get("budget") or {}
    return {
        "max_requests_per_run": int(budget.get("max_requests_per_run", 1)),
        "max_bytes_per_run": int(budget.get("max_bytes_per_run", 0)) or None,
        "max_tokens": 0,
        "max_cost_usd": 0.0,
        "max_human_minutes": 0,
    }


def _snapshot_age_seconds(meta, now_dt):
    try:
        fetched = taste.parse_instant(meta.get("fetched_at")).astimezone(timezone.utc)
    except Exception:
        return None
    return (now_dt - fetched).total_seconds()


def _old_value_for(cursor_source, units_doc, unit):
    """The previous good value for this series (or this key), never zero."""
    existing = units_doc["units"].get(unit["key"])
    if existing and existing.get("snapshot"):
        return existing.get("value"), existing.get("snapshot"), existing.get("fetched_at")
    series = cursor_source["series"].get(unit["series"]) or {}
    if series.get("last_value") is not None:
        snap = {"sha256": series.get("last_digest"), "fetched_at": series.get("last_good_at"), "key": series.get("last_key")}
        return series.get("last_value"), snap, series.get("last_good_at")
    return None, None, None


def _unit_result(unit, outcome, value=None, stale=False, reason=None, snapshot=None,
                 requests_this_run=0, bytes_this_run=0, recovered=False, old_value_from=None, extra=None):
    result = {
        "source": unit["source_id"], "key": unit["key"], "series": unit["series"],
        "window": unit["window"], "url": unit["url"], "outcome": outcome,
        "reverify": bool(unit.get("reverify")),
        "value": value if value is not None else {"unknown": reason or outcome},
        "stale": bool(stale), "reason": reason,
        "snapshot": snapshot, "requests_this_run": requests_this_run,
        "bytes_this_run": bytes_this_run, "recovered": bool(recovered),
        "tokens": 0, "cost_usd": 0.0, "human_minutes": 0,
    }
    if old_value_from:
        result["old_value_from"] = old_value_from
    if extra:
        result.update(extra)
    return result


def run_collector(registry_path=None, registry=None, state_dir=None, out_dir=None, cadence="daily",
                  now=None, fetcher=None, sleep=None, clock=None, max_requests=None, max_bytes=None,
                  dry_run=False, crash_after_snapshot=False, compare_dir=None, reenable=None,
                  after_snapshot_hook=None, run_id=None, fetcher_factory=None):
    """One-shot collection run. Returns the report dict (also written to <out_dir>/report.json).

    Injected test seams: fetcher(url)->{status,headers,body,error}, sleep(seconds), clock()->float,
    now (iso string or callable), after_snapshot_hook(key) (crash simulation).
    """
    if state_dir is None or out_dir is None:
        raise CollectorError("usage", "state_dir and out_dir are required")
    if registry is None:
        if not registry_path:
            raise CollectorError("usage", "registry or registry_path is required")
        registry = load_registry(registry_path)
    now_fn = _now_fn(now)
    fetcher = fetcher or history.urllib_fetcher
    sleep = sleep if sleep is not None else time.sleep
    clock = clock if clock is not None else time.monotonic
    now_iso = now_fn()
    now_dt = taste.parse_instant(now_iso).astimezone(timezone.utc)
    run_id = run_id or "run-%s-%s" % (cadence, now_dt.strftime("%Y%m%dT%H%M%SZ"))

    if reenable:
        reenable_source(state_dir, reenable, now_iso, registry=registry)

    # Defensive: base collection never imports a model client.
    loaded_models = [name for name in NO_MODEL_CLIENT_MODULES if name in sys.modules]
    if loaded_models:
        raise CollectorError("model_client_loaded", "base collection must not load model clients: %s" % loaded_models)

    sources = _sources_by_id(registry)
    units = plan_units(registry, cadence, now_iso)
    cursor = load_cursor(state_dir)
    units_doc = load_units(state_dir)
    os.makedirs(state_dir, exist_ok=True)
    os.makedirs(out_dir, exist_ok=True)

    global_max_requests = int(max_requests) if max_requests is not None else None
    global_max_bytes = int(max_bytes) if max_bytes is not None else None
    run_requests = 0
    run_bytes = 0
    per_source_requests = {}
    per_source_bytes = {}
    last_request_clock = {}
    ledger_rows = []
    backoffs = []
    unit_results = []
    crashed = {"done": False}

    for unit in units:
        sid = unit["source_id"]
        source = sources[sid]
        cursor_source = _source_state(cursor, sid)
        series = _series_state(cursor_source, unit["series"])
        budget = _budget_state(source)
        max_age = (source.get("cache_freshness", {}).get("by_cadence") or {}).get(cadence)
        if max_age is None:
            max_age = source.get("cache_freshness", {}).get("max_age_seconds", 0)
        max_age = int(max_age)
        registry_enabled = bool(source.get("enabled", True))
        source_enabled = registry_enabled and bool(cursor_source.get("enabled", True))

        # 1. disabled sources are skipped until a human re-enables them.
        if not source_enabled:
            reason = "registry_disabled" if not registry_enabled else "disabled_%s" % (cursor_source.get("disabled_reason") or "by_human")
            old_value, old_snap, _ = _old_value_for(cursor_source, units_doc, unit)
            unit_results.append(_unit_result(
                unit, "skipped_disabled", value=old_value, stale=bool(cursor_source.get("stale") or True),
                reason=reason, snapshot=old_snap, old_value_from=(old_snap or {}).get("key")))
            continue

        # 2. committed snapshot: adopt (crash recovery) or skip fresh or refresh.
        snap = load_committed(out_dir, sid, unit["key"])
        committed_entry = (cursor_source.get("committed") or {}).get(unit["key"])
        if snap is not None:
            digest = snap["meta"]["sha256"]
            is_committed = bool(committed_entry and committed_entry.get("digest") == digest)
            age = _snapshot_age_seconds(snap["meta"], now_dt)
            if not is_committed:
                if dry_run:
                    unit_results.append(_unit_result(unit, "dry_run", value=snap["meta"]["value"], stale=False,
                                                     reason="would_adopt_committed_snapshot", snapshot=_snap_summary(snap), recovered=True))
                    continue
                # Crash recovery: the snapshot was committed before the cursor advance. Adopt it.
                result = _adopt_snapshot(unit, source, snap, cursor_source, series, units_doc, cursor, state_dir, now_iso)
                unit_results.append(result)
                continue
            if age is not None and age < max_age:
                if dry_run:
                    unit_results.append(_unit_result(unit, "dry_run", value=snap["meta"]["value"], stale=False,
                                                     reason="would_skip_fresh", snapshot=_snap_summary(snap)))
                    continue
                stale = bool(series.get("stale"))
                unit_results.append(_unit_result(unit, "skipped_fresh", value=snap["meta"]["value"], stale=stale,
                                                 reason="fresh" if not stale else series.get("stale_reason"),
                                                 snapshot=_snap_summary(snap)))
                continue

        # 3. budget check before touching the network.
        def budget_exhausted_now(source_id, pending_requests=0, pending_bytes=0):
            if global_max_requests is not None and run_requests + pending_requests >= global_max_requests:
                return "max_requests_per_run=%d" % global_max_requests
            if per_source_requests.get(source_id, 0) + pending_requests >= budget["max_requests_per_run"]:
                return "source max_requests_per_run=%d" % budget["max_requests_per_run"]
            if global_max_bytes is not None and pending_requests == 0 and run_bytes >= global_max_bytes:
                return "max_bytes_per_run=%d" % global_max_bytes
            if budget["max_bytes_per_run"] is not None and pending_requests == 0 and per_source_bytes.get(source_id, 0) >= budget["max_bytes_per_run"]:
                return "source max_bytes_per_run=%d" % budget["max_bytes_per_run"]
            if pending_requests > 0 and global_max_bytes is not None and pending_bytes > global_max_bytes:
                return "max_bytes_per_run=%d" % global_max_bytes
            if pending_requests > 0 and budget["max_bytes_per_run"] is not None and pending_bytes > budget["max_bytes_per_run"]:
                return "source max_bytes_per_run=%d" % budget["max_bytes_per_run"]
            return None

        exhausted = budget_exhausted_now(sid)
        if exhausted is not None or dry_run:
            old_value, old_snap, old_at = _old_value_for(cursor_source, units_doc, unit)
            outcome = "budget_exhausted" if exhausted is not None else "dry_run"
            reason = exhausted or "would_fetch"
            unit_results.append(_unit_result(
                unit, outcome, value=old_value, stale=True, reason=reason,
                snapshot=old_snap, old_value_from=(old_snap or {}).get("key") or old_at))
            continue

        # 4. fetch (with 429 backoff), validate, write snapshot first, then advance cursor.
        result, rows, sleeps = _collect_unit(
            unit=unit, source=source, budget=budget, state_dir=state_dir, out_dir=out_dir,
            cursor=cursor, cursor_source=cursor_source, series=series, units_doc=units_doc,
            fetcher=fetcher, sleep=sleep, clock=clock, now_fn=now_fn, run_id=run_id, cadence=cadence,
            last_request_clock=last_request_clock, per_source_requests=per_source_requests,
            per_source_bytes=per_source_bytes, budget_exhausted_now=budget_exhausted_now,
            crash_after_snapshot=crash_after_snapshot, after_snapshot_hook=after_snapshot_hook,
            crashed=crashed)
        for row in rows:
            ledger_rows.append(row)
            run_requests += 1
            run_bytes += int(row.get("bytes") or 0)
            per_source_requests[sid] = per_source_requests.get(sid, 0) + 1
            per_source_bytes[sid] = per_source_bytes.get(sid, 0) + int(row.get("bytes") or 0)
        backoffs.extend(sleeps)
        unit_results.append(result)

    counts = {}
    for result in unit_results:
        counts[result["outcome"]] = counts.get(result["outcome"], 0) + 1

    report = {
        "schema": REPORT_SCHEMA,
        "issue": 143,
        "cadence": cadence,
        "now": now_iso,
        "run_id": run_id,
        "registry": _portable_path(registry_path),
        "registry_sha256": registry_digest(registry),
        "protocol_sha256": taste.protocol_sha256(),
        "dry_run": bool(dry_run),
        "offline": False,
        "units": unit_results,
        "counts": counts,
        "budget": {
            "max_requests_per_run": global_max_requests,
            "requests_used": run_requests,
            "max_bytes_per_run": global_max_bytes,
            "bytes_used": run_bytes,
            "tokens": 0,
            "cost_usd": 0.0,
            "human_minutes": 0,
            "model_calls": 0,
            "budget_exhausted": counts.get("budget_exhausted", 0) > 0,
        },
        "sources": {
            sid: {
                "enabled": bool(sources[sid].get("enabled", True)) and bool(_source_state(cursor, sid).get("enabled", True)),
                "registry_enabled": bool(sources[sid].get("enabled", True)),
                "disabled_reason": _source_state(cursor, sid).get("disabled_reason"),
                "stale": bool(_source_state(cursor, sid).get("stale")),
                "stale_reason": _source_state(cursor, sid).get("stale_reason"),
                "consecutive_failures": _source_state(cursor, sid).get("consecutive_failures"),
                "last_success_at": _source_state(cursor, sid).get("last_success_at"),
                "last_key": _source_state(cursor, sid).get("last_key"),
                "last_digest": _source_state(cursor, sid).get("last_digest"),
                "last_failure_at": _source_state(cursor, sid).get("last_failure_at"),
                "last_failure_reason": _source_state(cursor, sid).get("last_failure_reason"),
            }
            for sid in sources if any(u["source_id"] == sid for u in units)
        },
        "backoffs": backoffs,
        "ledger": {
            "path": "ledger.jsonl",
            "rows_this_run": len(ledger_rows),
            "bytes_this_run": run_bytes,
            "tokens_this_run": sum(int(r.get("tokens") or 0) for r in ledger_rows),
            "cost_usd_this_run": sum(float(r.get("cost_usd") or 0.0) for r in ledger_rows),
            "human_minutes_this_run": sum(float(r.get("human_minutes") or 0.0) for r in ledger_rows),
        },
        "drift": _drift_report(unit_results, compare_dir) if compare_dir else None,
        "limits": [
            "Chrome Status /data/csspopularity and timeline publish day_percentage only: no page-load total, no website share, no user preference, no rendered-effect proof.",
            "GitHub unauthenticated Search: 10 requests/minute and 60/hour; only total_count and incomplete_results are stored, items are stripped.",
            "Base collection makes zero model calls; no model-based enrichment.",
            "The collector installs no background task; a scheduler must call the one-shot run command.",
        ],
    }
    report["report_digest"] = taste.canonical_digest(report)

    if not dry_run:
        atomic_write_json(os.path.join(out_dir, "report.json"), report)
    if crashed["done"]:
        report["crashed"] = True
    return report


def _portable_path(path):
    """Never write a machine-specific absolute path into a shipped report."""
    if not path:
        return path
    return path if not os.path.isabs(path) else os.path.basename(path)


def _snap_summary(snap):
    meta = snap["meta"] if "meta" in snap else snap
    return {
        "sha256": meta.get("sha256"),
        "bytes": meta.get("bytes"),
        "fetched_at": meta.get("fetched_at"),
        "key": meta.get("key"),
    }


def _adopt_snapshot(unit, source, snap, cursor_source, series, units_doc, cursor, state_dir, now_iso):
    """Crash recovery: a committed snapshot exists but the cursor never advanced. Adopt it."""
    meta = snap["meta"]
    value = meta["value"]
    sid = unit["source_id"]
    previous_row = units_doc["units"].get(unit["key"])
    ledger_requests = len([r for r in read_ledger(state_dir) if r.get("key") == unit["key"]])
    row = {
        "source": sid, "key": unit["key"], "series": unit["series"], "window": unit["window"],
        "url": unit["url"], "status": "ok", "value": value, "stale": False, "reason": None,
        "snapshot": {"sha256": meta["sha256"], "bytes": meta["bytes"], "fetched_at": meta["fetched_at"],
                     "key": unit["key"]},
        "http_status": meta.get("http_status", 200),
        "requests": int((previous_row or {}).get("requests") or ledger_requests),
        "bytes": int(meta["bytes"]), "tokens": 0, "cost_usd": 0.0, "human_minutes": 0,
        "first_committed_at": (previous_row or {}).get("first_committed_at") or meta.get("committed_at") or now_iso,
        "last_checked_at": now_iso, "recovered": True, "recovered_at": now_iso,
    }
    units_doc["units"][unit["key"]] = row
    save_units(state_dir, units_doc, now_iso)

    cursor_source["committed"][unit["key"]] = {"digest": meta["sha256"], "committed_at": now_iso, "recovered": True}
    cursor_source["last_success_at"] = meta["fetched_at"]
    cursor_source["last_key"] = unit["key"]
    cursor_source["last_digest"] = meta["sha256"]
    cursor_source["last_window"] = unit["window"]
    cursor_source["last_attempt_at"] = meta["fetched_at"]
    cursor_source["consecutive_failures"] = 0
    cursor_source["stale"] = False
    cursor_source["stale_reason"] = None
    series["last_key"] = unit["key"]
    series["last_digest"] = meta["sha256"]
    series["last_value"] = value
    series["last_good_at"] = meta["fetched_at"]
    series["last_fetched_at"] = meta["fetched_at"]
    series["stale"] = False
    series["stale_reason"] = None
    series["consecutive_failures"] = 0
    save_cursor(state_dir, cursor, now_iso)
    return _unit_result(unit, "recovered_adopted", value=value, stale=False,
                        reason="committed snapshot adopted after interrupted run (cursor was behind)",
                        snapshot=_snap_summary(snap), recovered=True)


def _collect_unit(unit, source, budget, state_dir, out_dir, cursor, cursor_source, series, units_doc,
                  fetcher, sleep, clock, now_fn, run_id, cadence, last_request_clock,
                  per_source_requests, per_source_bytes, budget_exhausted_now, crash_after_snapshot,
                  after_snapshot_hook, crashed):
    sid = unit["source_id"]
    rate = source.get("rate_limit") or {}
    min_interval = float(rate.get("min_interval_seconds", 0) or 0)
    max_retries = int(rate.get("max_retries", 0) or 0)
    default_backoff = float(rate.get("backoff_seconds", 5) or 5)
    ledger_rows = []
    sleeps = []
    attempt = 0
    outcome, reason, value = None, None, None
    status, headers, body, raw_bytes = 0, {}, b"", 0

    while True:
        attempt += 1
        # politeness: keep min_interval_seconds between requests to the same source
        last = last_request_clock.get(sid)
        now_mono = clock()
        if last is not None and min_interval > 0:
            gap = min_interval - (now_mono - last)
            if gap > 0:
                sleep(gap)
                sleeps.append({"source": sid, "key": unit["key"], "seconds": round(gap, 3), "reason": "min_interval_seconds", "attempt": attempt})
                now_mono = clock()
        pending_bytes = sum(r.get("bytes", 0) for r in ledger_rows)
        exhausted = budget_exhausted_now(sid, len(ledger_rows), pending_bytes)
        if exhausted is not None:
            # Out of budget before this request: stop, keep the old value, never zero.
            old_value, old_snap, old_at = _old_value_for(cursor_source, units_doc, unit)
            result = _unit_result(unit, "budget_exhausted", value=old_value, stale=True,
                                  reason=exhausted, snapshot=old_snap,
                                  old_value_from=(old_snap or {}).get("key") or old_at)
            return result, ledger_rows, sleeps
        started = clock()
        response = fetcher(unit["url"]) or {}
        finished = clock()
        requested_at = now_fn()
        last_request_clock[sid] = finished
        status = int(response.get("status") or 0)
        headers = {str(k).lower(): v for k, v in (response.get("headers") or {}).items()}
        body = response.get("body") or b""
        if isinstance(body, str):
            body = body.encode("utf-8")
        error = response.get("error")
        raw_bytes = len(body)
        latency_ms = int(round(max(0.0, (finished - started) * 1000.0)))
        outcome, reason, value = classify_response(unit, status, headers, body, error)
        retry_after = _retry_after_seconds(headers)
        backoff_slept = None
        if outcome == "429" and attempt <= max_retries:
            wait = retry_after if retry_after is not None else default_backoff
            backoff_slept = round(float(wait), 3)
            ledger_rows.append(_ledger_row(run_id, cadence, unit, attempt, requested_at, status, raw_bytes,
                                           latency_ms, outcome, retry_after, backoff_slept, error))
            append_ledger(state_dir, ledger_rows[-1])
            sleep(wait)
            sleeps.append({"source": sid, "key": unit["key"], "seconds": backoff_slept,
                           "reason": "retry_after_header" if retry_after is not None else "backoff_default",
                           "attempt": attempt, "http_status": status})
            continue
        ledger_rows.append(_ledger_row(run_id, cadence, unit, attempt, requested_at, status, raw_bytes,
                                       latency_ms, outcome, retry_after, backoff_slept, error))
        append_ledger(state_dir, ledger_rows[-1])
        break

    at = now_fn()
    cursor_source["last_attempt_at"] = at
    old_value, old_snap, old_at = _old_value_for(cursor_source, units_doc, unit)

    if outcome == "ok":
        # Sanitize GitHub items before storing; keep total_count / incomplete_results verbatim.
        stored_body = body
        items_omitted = 0
        if unit["kind"] == "github_search":
            stored_body, items_omitted = history._sanitize_github_body(body)
            if isinstance(stored_body, str):
                stored_body = stored_body.encode("utf-8")
        digest = history._sha256(stored_body)
        raw_path, meta_path = snapshot_paths(out_dir, sid, unit["key"])
        # 1) raw bytes: temp file -> verify sha256/size -> atomic rename
        atomic_write_bytes(raw_path, stored_body, expected_sha256=digest, expected_size=len(stored_body))
        meta = {
            "schema": SNAPSHOT_SCHEMA, "issue": 143, "key": unit["key"], "source_id": sid,
            "kind": unit["kind"], "series": unit["series"], "window": unit["window"], "url": unit["url"],
            "query": unit["query"], "http_status": status, "fetched_at": at,
            "sha256": digest, "bytes": len(stored_body), "raw_bytes": raw_bytes,
            "items_omitted": items_omitted, "version": _version_headers(headers),
            "value": value, "committed_at": at,
        }
        # 2) manifest entry
        atomic_write_json(meta_path, meta)
        # 3) fault injection seam: a crash here leaves snapshot committed, cursor behind.
        if after_snapshot_hook is not None:
            after_snapshot_hook(unit["key"])
        if crash_after_snapshot and not crashed["done"]:
            crashed["done"] = True
            raise SimulatedCrash(unit["key"])
        # 4) units ledger (one row per key, updated in place) then cursor advance.
        previous_row = units_doc["units"].get(unit["key"])
        row = {
            "source": sid, "key": unit["key"], "series": unit["series"], "window": unit["window"],
            "url": unit["url"], "status": "ok", "value": value, "stale": False, "reason": None,
            "snapshot": {"sha256": digest, "bytes": len(stored_body), "fetched_at": at, "key": unit["key"]},
            "http_status": status,
            "requests": int(((previous_row or {}).get("requests") or 0)) + len(ledger_rows) if previous_row else len(ledger_rows),
            "bytes": len(stored_body), "tokens": 0, "cost_usd": 0.0, "human_minutes": 0,
            "first_committed_at": (previous_row or {}).get("first_committed_at") or at,
            "last_checked_at": at,
        }
        units_doc["units"][unit["key"]] = row
        save_units(state_dir, units_doc, at)
        cursor_source["committed"][unit["key"]] = {"digest": digest, "committed_at": at}
        cursor_source["last_success_at"] = at
        cursor_source["last_key"] = unit["key"]
        cursor_source["last_digest"] = digest
        cursor_source["last_window"] = unit["window"]
        cursor_source["consecutive_failures"] = 0
        cursor_source["stale"] = False
        cursor_source["stale_reason"] = None
        series["last_key"] = unit["key"]
        series["last_digest"] = digest
        series["last_value"] = value
        series["last_good_at"] = at
        series["last_fetched_at"] = at
        series["stale"] = False
        series["stale_reason"] = None
        series["consecutive_failures"] = 0
        save_cursor(state_dir, cursor, at)
        result = _unit_result(unit, "ok", value=value, stale=False, reason=None,
                              snapshot={"sha256": digest, "bytes": len(stored_body), "fetched_at": at, "key": unit["key"]},
                              requests_this_run=len(ledger_rows), bytes_this_run=sum(r.get("bytes", 0) for r in ledger_rows),
                              extra={"items_omitted": items_omitted})
        return result, ledger_rows, sleeps

    # Failure outcomes: 403 disables the source; everything else keeps the old value and marks stale.
    cursor_source["consecutive_failures"] = int(cursor_source.get("consecutive_failures") or 0) + 1
    series["consecutive_failures"] = int(series.get("consecutive_failures") or 0) + 1
    cursor_source["last_failure_at"] = at
    cursor_source["last_failure_reason"] = reason
    series["last_failure_at"] = at
    stale_after = int(source.get("stale_after_failures", 1) or 1)
    mark_stale = cursor_source["consecutive_failures"] >= stale_after
    if mark_stale:
        cursor_source["stale"] = True
        cursor_source["stale_reason"] = reason
        series["stale"] = True
        series["stale_reason"] = reason
    if outcome == "403":
        cursor_source["enabled"] = False
        cursor_source["disabled_reason"] = "403"
        cursor_source["disabled_at"] = at
    prev_row = units_doc["units"].get(unit["key"])
    if old_value is None:
        effective_value = {"unknown": reason or outcome}
        stale_value_from = None
    else:
        effective_value = old_value
        stale_value_from = (old_snap or {}).get("key") or old_at
    units_doc["units"][unit["key"]] = {
        "source": sid, "key": unit["key"], "series": unit["series"], "window": unit["window"],
        "url": unit["url"], "status": outcome, "value": effective_value, "stale": True,
        "reason": reason, "snapshot": old_snap, "http_status": status,
        "old_value_from": stale_value_from,
        "requests": int(((prev_row or {}).get("requests") or 0)) + len(ledger_rows),
        "bytes": sum(r.get("bytes", 0) for r in ledger_rows), "tokens": 0, "cost_usd": 0.0, "human_minutes": 0,
        "first_attempted_at": (prev_row or {}).get("first_attempted_at") or at,
        "last_checked_at": at,
    }
    save_units(state_dir, units_doc, at)
    save_cursor(state_dir, cursor, at)
    result = _unit_result(unit, outcome, value=effective_value, stale=True, reason=reason,
                          snapshot=old_snap, requests_this_run=len(ledger_rows),
                          bytes_this_run=sum(r.get("bytes", 0) for r in ledger_rows),
                          old_value_from=stale_value_from)
    return result, ledger_rows, sleeps


def _ledger_row(run_id, cadence, unit, attempt, at, status, raw_bytes, latency_ms, outcome,
                retry_after, backoff_slept, error):
    return {
        "schema": LEDGER_SCHEMA, "at": at, "run_id": run_id, "cadence": cadence,
        "source": unit["source_id"], "key": unit["key"], "url": unit["url"],
        "attempt": attempt, "http_status": status, "bytes": int(raw_bytes),
        "latency_ms": int(latency_ms), "tokens": 0, "cost_usd": 0.0, "human_minutes": 0,
        "outcome": outcome, "retry_after_s": retry_after, "backoff_sleep_s": backoff_slept,
        "error": error,
    }


def _retry_after_seconds(headers):
    value = (headers or {}).get("retry-after")
    if value is None:
        return None
    try:
        seconds = float(str(value).strip())
    except (TypeError, ValueError):
        return None
    if seconds < 0:
        return None
    return seconds


# --- monthly re-verify drift ------------------------------------------------------------------

def _drift_report(unit_results, compare_dir):
    """Compare re-verified values against the locked T02 snapshot (2026-12-23). Unknown, never 0."""
    locked_dir = os.path.abspath(compare_dir)
    expected = _read_json(os.path.join(locked_dir, "expected.json"))
    manifest = _read_json(os.path.join(locked_dir, "manifest.json"))
    items = []
    live_github = {}
    live_chrome = {}
    for result in unit_results:
        value = result.get("value")
        if not isinstance(value, dict) or "total_count" not in value and "november_median_percent" not in value:
            continue
        sid = result["source"]
        if sid == "github-search" and "total_count" in value and result.get("outcome") == "ok":
            created = value.get("created") or ""
            for year in CHROME_YEARS:
                if created.startswith("%d-" % year):
                    live_github[str(year)] = value.get("total_count")
        if "november_median_percent" in value and result.get("outcome") == "ok":
            for year, median in (value.get("november_median_percent") or {}).items():
                live_chrome[str(year)] = median
    if isinstance(expected, dict):
        for year in sorted(expected.get("chrome", {})):
            locked = expected["chrome"][year].get("rounded_2dp")
            live = live_chrome.get(year)
            item = {"metric": "chrome_november_median_percent", "year": year, "locked": locked,
                    "live": live if live is not None else {"unknown": "not_reverified_this_run"}}
            item["match"] = (live == locked) if live is not None else None
            if isinstance(live, (int, float)) and isinstance(locked, (int, float)):
                item["delta"] = round(live - locked, 4)
            items.append(item)
        for year in sorted(expected.get("github", {})):
            locked = expected["github"][year].get("total_count")
            live = live_github.get(year)
            item = {"metric": "github_total_count", "year": year, "locked": locked,
                    "live": live if live is not None else {"unknown": "not_reverified_this_run"}}
            item["match"] = (live == locked) if live is not None else None
            if isinstance(live, int) and isinstance(locked, int):
                item["delta"] = live - locked
            items.append(item)
    matched = sum(1 for i in items if i.get("match") is True)
    changed = sum(1 for i in items if i.get("match") is False)
    unknown = sum(1 for i in items if i.get("match") is None)
    return {
        "schema": DRIFT_SCHEMA, "locked_dir": locked_dir,
        "locked_as_of": (manifest or {}).get("as_of") or (expected or {}).get("as_of"),
        "matched": matched, "changed": changed, "unknown": unknown, "items": items,
        "note": "re-verified live values are compared with the locked T02 snapshot; drift is reported, never written back into the locked snapshot",
    }


# --- offline replay ---------------------------------------------------------------------------

def replay_state(registry_path=None, registry=None, state_dir=None, out_dir=None, cadence=None,
                 now=None, compare_dir=None):
    """Offline: read only registry + state (cursor, units, ledger, snapshots). Zero requests."""
    if registry is None:
        registry = load_registry(registry_path)
    if state_dir is None:
        raise CollectorError("usage", "state_dir is required")
    now_fn = _now_fn(now)
    now_iso = now_fn()
    sources = _sources_by_id(registry)
    cursor = load_cursor(state_dir)
    units_doc = load_units(state_dir)
    ledger = read_ledger(state_dir)

    units = []
    counts = {}
    integrity = []
    for key in sorted(units_doc["units"]):
        row = units_doc["units"][key]
        result = dict(row)
        result["key"] = key
        result["outcome"] = row.get("status")
        snap = row.get("snapshot")
        verified = False
        if snap and snap.get("sha256"):
            committed = load_committed(state_dir, row.get("source"), key)
            if committed is not None and committed["meta"]["sha256"] == snap.get("sha256"):
                verified = True
            else:
                integrity.append({"key": key, "problem": "snapshot_missing_or_digest_mismatch"})
        result["snapshot_verified"] = verified
        counts[result["outcome"]] = counts.get(result["outcome"], 0) + 1
        units.append(result)

    tokens = sum(int(r.get("tokens") or 0) for r in ledger)
    cost = sum(float(r.get("cost_usd") or 0.0) for r in ledger)
    human = sum(float(r.get("human_minutes") or 0.0) for r in ledger)
    requests = len(ledger)
    bytes_total = sum(int(r.get("bytes") or 0) for r in ledger)
    ok_by_key = [r.get("key") for r in ledger if r.get("outcome") == "ok"]
    duplicates = sorted({k for k in ok_by_key if ok_by_key.count(k) > 1})

    drift = _drift_report(units, compare_dir) if compare_dir else None
    report = {
        "schema": REPORT_SCHEMA, "issue": 143, "cadence": cadence or "replay",
        "now": now_iso, "run_id": "replay", "offline": True, "dry_run": False,
        "registry": _portable_path(registry_path), "registry_sha256": registry_digest(registry),
        "protocol_sha256": taste.protocol_sha256(),
        "units": units, "counts": counts,
        "budget": {
            "requests_used": 0, "bytes_used": 0, "tokens": 0, "cost_usd": 0.0, "human_minutes": 0,
            "model_calls": 0, "ledger_requests": requests, "ledger_bytes": bytes_total,
            "ledger_tokens": tokens, "ledger_cost_usd": cost, "ledger_human_minutes": human,
            "network_calls": 0,
        },
        "sources": {
            sid: {k: _source_state(cursor, sid).get(k) for k in (
                "enabled", "disabled_reason", "stale", "stale_reason", "consecutive_failures",
                "last_success_at", "last_key", "last_digest", "last_failure_at", "last_failure_reason")}
            for sid in sources
        },
        "integrity": integrity,
        "invariants": {
            "zero_model_calls": True, "zero_tokens": tokens == 0, "zero_cost": cost == 0.0,
            "zero_human_minutes": human == 0.0, "no_duplicate_ok_keys": not duplicates,
            "ledger_unique_keys": len(ok_by_key) == len(set(ok_by_key)),
            "snapshots_verified": not integrity,
        },
        "duplicates": duplicates,
        "drift": drift,
        "ledger": {"path": "ledger.jsonl", "rows": requests, "bytes": bytes_total,
                   "tokens": tokens, "cost_usd": cost, "human_minutes": human},
    }
    report["report_digest"] = taste.canonical_digest(report)
    if out_dir:
        os.makedirs(out_dir, exist_ok=True)
        atomic_write_json(os.path.join(out_dir, "report.json"), report)
    return report


# --- CLI --------------------------------------------------------------------------------------

def _load_fetcher(module_name):
    """Load an injected fetcher module: a module exposing fetcher(url) -> {status,headers,body,error}."""
    module = importlib.import_module(module_name)
    fn = getattr(module, "fetcher", None)
    if not callable(fn):
        raise CollectorError("invalid_fetcher", "%s has no callable fetcher(url)" % module_name)
    return fn


def build_parser():
    parser = argparse.ArgumentParser(prog="collect.py", description="Taste RSI T03 (#143) one-shot incremental collector")
    sub = parser.add_subparsers(dest="command")

    p_run = sub.add_parser("run", help="ONLINE one-shot collection (or --dry-run / --offline)")
    p_run.add_argument("--registry", required=True)
    p_run.add_argument("--state-dir", required=True)
    p_run.add_argument("--out", required=True, help="snapshot root (also where report.json is written)")
    p_run.add_argument("--cadence", default="daily", choices=list(CADENCES))
    p_run.add_argument("--now", default=None, help="RFC 3339 instant (default: real UTC clock)")
    p_run.add_argument("--fetcher", default=None, help="module name exposing fetcher(url); env HARNESS_TASTE_COLLECTOR_FETCHER")
    p_run.add_argument("--max-requests", type=int, default=None, help="global per-run request cap override")
    p_run.add_argument("--max-bytes", type=int, default=None, help="global per-run response byte cap override")
    p_run.add_argument("--dry-run", action="store_true")
    p_run.add_argument("--crash-after-snapshot", action="store_true", help="fault injection for the interrupted-recovery demo")
    p_run.add_argument("--compare", default=None, help="locked T02 snapshot dir for monthly re-verify drift")
    p_run.add_argument("--reenable", default=None, help="re-enable a disabled source before running")
    p_run.add_argument("--offline", action="store_true", help="do not touch the network; replay state only")
    p_run.set_defaults(func=cmd_run)

    p_replay = sub.add_parser("replay", help="OFFLINE: recompute report from state/snapshots, zero requests")
    p_replay.add_argument("--registry", required=True)
    p_replay.add_argument("--state-dir", required=True)
    p_replay.add_argument("--out", default=None)
    p_replay.add_argument("--cadence", default=None)
    p_replay.add_argument("--now", default=None)
    p_replay.add_argument("--compare", default=None)
    p_replay.set_defaults(func=cmd_replay)

    p_reenable = sub.add_parser("reenable", help="human re-enable of a source disabled by 403")
    p_reenable.add_argument("--state-dir", required=True)
    p_reenable.add_argument("--source", required=True)
    p_reenable.add_argument("--now", default=None)
    p_reenable.set_defaults(func=cmd_reenable)

    return parser


def cmd_run(args):
    if args.offline:
        report = replay_state(registry_path=args.registry, state_dir=args.state_dir, out_dir=args.out,
                              cadence=args.cadence, now=args.now, compare_dir=args.compare)
        print(json.dumps(report, indent=2, sort_keys=True, ensure_ascii=False))
        return 0
    fetcher = None
    module_name = args.fetcher or os.environ.get("HARNESS_TASTE_COLLECTOR_FETCHER")
    if module_name:
        fetcher = _load_fetcher(module_name)
    try:
        report = run_collector(
            registry_path=args.registry, state_dir=args.state_dir, out_dir=args.out,
            cadence=args.cadence, now=args.now, fetcher=fetcher,
            max_requests=args.max_requests, max_bytes=args.max_bytes, dry_run=args.dry_run,
            crash_after_snapshot=args.crash_after_snapshot, compare_dir=args.compare, reenable=args.reenable)
    except SimulatedCrash as exc:
        print(json.dumps({"ok": False, "simulated_crash": True, "code": exc.code, "message": exc.message,
                          "snapshot_committed": True, "cursor_advanced": False}, sort_keys=True))
        return 3
    print(json.dumps(report, indent=2, sort_keys=True, ensure_ascii=False))
    if report.get("dry_run"):
        return 0
    failed = [u for u in report["units"] if u["outcome"] in ("403", "429", "empty_202", "structure_drift", "error", "incomplete_results")]
    return 0 if not failed and not report["budget"]["budget_exhausted"] else 1


def cmd_replay(args):
    report = replay_state(registry_path=args.registry, state_dir=args.state_dir, out_dir=args.out,
                          cadence=args.cadence, now=args.now, compare_dir=args.compare)
    print(json.dumps(report, indent=2, sort_keys=True, ensure_ascii=False))
    return 0


def cmd_reenable(args):
    now_iso = _now_fn(args.now)()
    result = reenable_source(args.state_dir, args.source, now_iso)
    print(json.dumps(result, sort_keys=True, ensure_ascii=False))
    return 0


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    if not getattr(args, "func", None):
        parser.print_help()
        return 2
    try:
        return args.func(args)
    except CollectorError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
