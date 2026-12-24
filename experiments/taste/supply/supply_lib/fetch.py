"""Online fetch path: guarded fetcher, retry/backoff, ledger, degradation, snapshot assembly.

Only `run_fetch` with `fetcher=None` uses the network (`urllib_fetcher`, a single GET per URL).
Tests and replay inject a fake fetcher or read a committed snapshot; replay never imports urllib.
"""
from __future__ import annotations

import hashlib
import json
import os
import re
import time
import urllib.error
import urllib.parse
import urllib.request

from .common import (
    SupplyError, SNAPSHOT_SCHEMA, REPORT_SCHEMA, LEDGER_SCHEMA, RAW_SCHEMA, CURSOR_SCHEMA,
    atomic_write_json, canonical_digest, digest_text, now_fn, portable_path, read_json, utc_now_iso,
    taste,
)
from .registry import (is_fetchable, plan_requests, downloads_source, downloads_requests, sources_by_id, registry_digest)
from . import providers
from .analysis import detect_copies

SUPPLY_USER_AGENT = "harness-taste-t04/1.0 (+https://github.com/Danceiny/harness issue 144; public read-only)"
VERSION_HEADERS = ("etag", "last-modified", "date", "cache-control", "expires")


def urllib_fetcher(url, timeout=30):
    """One GET. Returns {status, headers (lower-case names), body (bytes), error}."""
    request = urllib.request.Request(url, headers={"User-Agent": SUPPLY_USER_AGENT, "Accept": "*/*"})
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
    except Exception as exc:  # URLError, timeout, connection reset...
        return {"status": 0, "headers": {}, "body": b"", "error": "%s: %s" % (type(exc).__name__, exc)}


class GuardedFetcher:
    """Refuses any URL that is not on the fetch plan: a not_allowed / disabled source can never be
    requested, even by mistake."""

    def __init__(self, fetcher, allowed_urls):
        self.fetcher = fetcher
        self.allowed_urls = allowed_urls
        self.calls = []

    def __call__(self, url):
        if url not in self.allowed_urls:
            raise SupplyError("source_not_allowed", "refusing to fetch a URL not on the fetch plan: %s" % url)
        self.calls.append(url)
        return self.fetcher(url)


# --- state (only for 403 persistence across runs; optional) ------------------------------------

def load_cursor(state_dir):
    cursor = read_json(os.path.join(state_dir or "", "cursor.json")) if state_dir else None
    if not isinstance(cursor, dict):
        cursor = {"schema": CURSOR_SCHEMA, "updated_at": None, "sources": {}}
    if cursor.get("schema") != CURSOR_SCHEMA:
        raise SupplyError("invalid_cursor", "unexpected cursor schema %r" % cursor.get("schema"))
    cursor.setdefault("sources", {})
    return cursor


def save_cursor(state_dir, cursor, now_iso):
    if not state_dir:
        return
    cursor["updated_at"] = now_iso
    atomic_write_json(os.path.join(state_dir, "cursor.json"), cursor)


def reenable_source(state_dir, source_id, now_iso):
    cursor = load_cursor(state_dir)
    state = cursor["sources"].setdefault(source_id, {})
    state.update({"enabled": True, "disabled_reason": None, "disabled_at": None, "reenabled_at": now_iso})
    save_cursor(state_dir, cursor, now_iso)
    return {"reenabled": source_id, "at": now_iso}


# --- response classification ------------------------------------------------------------------

def classify_response(request, status, headers, body, error):
    """Returns (outcome, reason, parsed_or_None, raw_bytes). Outcomes:
    ok | 403 | 429 | empty_202 | structure_drift | error"""
    if error is not None and not status:
        return "error", "fetch_failed: %s" % error, None, len(body or b"")
    if status == 0:
        return "error", "fetch_failed: %s" % (error or "no_response"), None, len(body or b"")
    if status in (401, 403):
        return "403", "forbidden_%d: source disabled, not retried, not bypassed" % status, None, len(body or b"")
    if status == 429:
        return "429", "rate_limited_429", None, len(body or b"")
    if status == 202:
        return "empty_202", "empty_202: http_202 body_bytes=%d" % len(body or b""), None, len(body or b"")
    if status != 200:
        return "error", "http_%d" % status, None, len(body or b"")
    kind = request["kind"]
    try:
        if kind == "npm_search":
            parsed = providers.parse_npm_search(body, request.get("term"), int(request.get("size", 25)))
        elif kind == "wordpress_themes":
            parsed = providers.parse_wordpress_themes(body, request.get("term"), int(request.get("per_page", 100)), int(request.get("page", 1)))
        elif kind == "product_hunt_atom":
            parsed = providers.parse_producthunt_feed(body)
        elif kind == "npm_downloads_point":
            parsed = providers.parse_npm_downloads(body, request.get("package"))
        else:
            return "structure_drift", "unknown request kind %r" % kind, None, len(body or b"")
    except SupplyError as exc:
        if exc.code == "empty_202":
            return "empty_202", exc.message, None, len(body or b"")
        return "structure_drift", "%s: %s" % (exc.code, exc.message), None, len(body or b"")
    return "ok", None, parsed, len(body or b"")


def _retry_after_seconds(headers):
    value = (headers or {}).get("retry-after")
    if value is None:
        return None
    try:
        seconds = float(str(value).strip())
    except (TypeError, ValueError):
        return None
    return seconds if seconds >= 0 else None


def _version_headers(headers):
    return {k: headers[k] for k in VERSION_HEADERS if k in headers}


def _ledger_row(run_id, request, attempt, at, status, raw_bytes, latency_ms, outcome, retry_after, backoff_slept, error):
    return {
        "schema": LEDGER_SCHEMA, "at": at, "run_id": run_id, "source": request["source_id"],
        "track": request.get("track"), "role": request.get("role"), "term": request.get("term"),
        "package": request.get("package"), "url": request["url"], "attempt": attempt,
        "http_status": status, "bytes": int(raw_bytes), "latency_ms": int(latency_ms),
        "tokens": 0, "cost_usd": 0.0, "human_minutes": 0, "outcome": outcome,
        "retry_after_s": retry_after, "backoff_sleep_s": backoff_slept, "error": error,
    }


def append_ledger(out_dir, row):
    path = os.path.join(out_dir, "ledger.jsonl")
    line = json.dumps(row, sort_keys=True, separators=(",", ":"), ensure_ascii=False) + "\n"
    with open(path, "a", encoding="utf-8") as handle:
        handle.write(line)
        handle.flush()


def read_ledger(snapshot_dir):
    path = os.path.join(snapshot_dir or "", "ledger.jsonl")
    rows = []
    if not os.path.isfile(path):
        return rows
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if line:
                rows.append(json.loads(line))
    return rows


class _RunState:
    def __init__(self, run_id, fetcher, sleep, clock, now_fn, out_dir, ledger_rows, max_requests=None):
        self.run_id = run_id
        self.fetcher = fetcher
        self.sleep = sleep
        self.clock = clock
        self.now_fn = now_fn
        self.out_dir = out_dir
        self.ledger_rows = ledger_rows
        self.max_requests = max_requests
        self.requests = 0
        self.last_clock = {}
        self.backoffs = []


def _request_with_retries(request, source, run):
    """One request with 429 backoff (Retry-After or default), min-interval politeness and
    per-run request budget. Every HTTP attempt is one ledger row."""
    rate = source.get("rate_limit") or {}
    min_interval = float(rate.get("min_interval_seconds", 0) or 0)
    max_retries = int(rate.get("max_retries", 0) or 0)
    default_backoff = float(rate.get("backoff_seconds", 3) or 3)
    max_per_run = int((source.get("budget") or {}).get("max_requests_per_run", rate.get("max_requests", 1)) or 1)
    sid = request["source_id"]
    attempts_for_source = sum(1 for r in run.ledger_rows if r.get("source") == sid)
    attempt = 0
    while True:
        attempt += 1
        if attempts_for_source >= max_per_run:
            return "budget_exhausted", "source max_requests_per_run=%d" % max_per_run, None, {"budget_exhausted": True}
        if run.max_requests is not None and run.requests >= run.max_requests:
            return "budget_exhausted", "max_requests_per_run=%d" % run.max_requests, None, {"budget_exhausted": True}
        last = run.last_clock.get(sid)
        now_mono = run.clock()
        if last is not None and min_interval > 0:
            gap = min_interval - (now_mono - last)
            if gap > 0:
                run.sleep(gap)
                run.backoffs.append({"source": sid, "url": request["url"], "seconds": round(gap, 3),
                                     "reason": "min_interval_seconds", "attempt": attempt})
                now_mono = run.clock()
        started = run.clock()
        response = run.fetcher(request["url"]) or {}
        finished = run.clock()
        requested_at = run.now_fn()
        run.last_clock[sid] = finished
        run.requests += 1
        attempts_for_source += 1
        status = int(response.get("status") or 0)
        headers = {str(k).lower(): v for k, v in (response.get("headers") or {}).items()}
        body = response.get("body") or b""
        if isinstance(body, str):
            body = body.encode("utf-8")
        error = response.get("error")
        latency_ms = int(round(max(0.0, (finished - started) * 1000.0)))
        outcome, reason, parsed, raw_bytes = classify_response(request, status, headers, body, error)
        retry_after = _retry_after_seconds(headers)
        backoff_slept = None
        if outcome == "429" and attempt <= max_retries:
            wait = retry_after if retry_after is not None else default_backoff
            backoff_slept = round(float(wait), 3)
            row = _ledger_row(run.run_id, request, attempt, requested_at, status, raw_bytes, latency_ms,
                              outcome, retry_after, backoff_slept, error)
            run.ledger_rows.append(row)
            append_ledger(run.out_dir, row)
            run.sleep(wait)
            run.backoffs.append({"source": sid, "url": request["url"], "seconds": backoff_slept,
                                 "reason": "retry_after_header" if retry_after is not None else "backoff_default",
                                 "attempt": attempt, "http_status": status})
            continue
        row = _ledger_row(run.run_id, request, attempt, requested_at, status, raw_bytes, latency_ms,
                          outcome, retry_after, backoff_slept, error)
        run.ledger_rows.append(row)
        append_ledger(run.out_dir, row)
        meta = {"url": request["url"], "http_status": status, "fetched_at": requested_at,
                "raw_bytes": raw_bytes, "version": _version_headers(headers)}
        return outcome, reason, parsed, meta


# --- previous snapshot fallback ---------------------------------------------------------------

def _load_previous(previous_dir):
    if not previous_dir:
        return None
    manifest = read_json(os.path.join(previous_dir, "manifest.json"))
    if not isinstance(manifest, dict) or manifest.get("schema") != SNAPSHOT_SCHEMA:
        return None
    sections = {}
    for sid in manifest.get("sources", {}):
        doc = read_json(os.path.join(previous_dir, "sources", sid + ".json"))
        if isinstance(doc, dict):
            sections[sid] = doc
    return {"dir": previous_dir, "manifest": manifest, "sections": sections}


def _old_section(previous, sid):
    if not previous:
        return None
    return previous["sections"].get(sid)


# --- source builders --------------------------------------------------------------------------

def _unknown(reason):
    return {"unknown": reason}


def _coverage(sample_count, total):
    if not isinstance(total, int) or total <= 0:
        return {"unknown": "search_total_zero_or_unknown"}
    return round(sample_count / float(total), 6)


def _relevance_summary(rows):
    counts = {"candidate_style_sample": 0, "needs_review": 0, "other_style_candidate": 0, "none": 0}
    for row in rows:
        rel = (row.get("relevant") or {}).get("relevance", "none")
        counts[rel] = counts.get(rel, 0) + 1
    return counts


def _build_npm_section(source, requests, run, previous_old):
    sid = source["id"]
    outcomes = {}
    primary_request = next(r for r in requests if r["role"] == "primary")
    outcome, reason, parsed, meta = _request_with_retries(primary_request, source, run)
    outcomes["primary"] = {"outcome": outcome, "reason": reason}
    raw_entries = []
    if outcome == "ok":
        rows = parsed["verified_sample"]
        copy_texts = parsed["copy_texts"]
        for row in rows:
            row["_copy_text"] = copy_texts.get(row["name"], "")
        copies = detect_copies(rows, "npm")
        for row in rows:
            row.pop("_copy_text", None)
        alias_probes = []
        for probe_req in requests:
            if probe_req["role"] != "alias_probe":
                continue
            p_outcome, p_reason, p_parsed, p_meta = _request_with_retries(probe_req, source, run)
            probe_row = {"term": probe_req["term"], "alias_role": probe_req.get("alias_role"),
                         "outcome": p_outcome}
            if p_outcome == "ok":
                probe_row["search_total"] = p_parsed["search_total"]
                probe_row["note"] = "alias probe only: its total is never added to the primary term total"
                raw_entries.append({"name": "npm-search--alias-%s" % probe_req["term"], "source_id": sid,
                                    "request": probe_req, "meta": p_meta,
                                    "payload": providers.sanitized_npm_search_payload(p_parsed)})
            else:
                probe_row["reason"] = p_reason
            alias_probes.append(probe_row)
        section = {
            "source_id": sid, "kind": "npm_search", "track": "supply", "status": "ok", "stale": False,
            "primary": {
                "term": parsed["term"], "search_total": parsed["search_total"],
                "verified_sample_count": len(rows),
                "pages_fetched": parsed["pages_fetched"], "pages_available": parsed["pages_available"],
                "page_size": parsed["page_size"], "objects_returned": parsed["objects_returned"],
                "deduped_out": parsed["deduped_out"],
                "coverage": _coverage(len(rows), parsed["search_total"]),
            },
            "alias_probes": alias_probes,
            "verified_sample": rows,
            "relevance_summary": _relevance_summary(rows),
            "template_copies": copies,
            "rule": "search_total is the API-reported total (fuzzy match); verified_sample is only the rows fetched and checked (top N by API order); never present the sample as the population",
            "raw_entries": [{"name": "npm-search--primary", "source_id": sid, "request": primary_request,
                             "meta": meta, "payload": providers.sanitized_npm_search_payload(parsed)}],
        }
        return section, raw_entries + section.pop("raw_entries"), outcomes
    # Failure: keep the previous snapshot's rows, mark stale, never fill zero.
    if previous_old and previous_old.get("verified_sample"):
        kept = [dict(r) for r in previous_old["verified_sample"]]
        for row in kept:
            row["carried_from_previous"] = True
        section = dict(previous_old)
        section.update({"status": outcome, "stale": True, "stale_reason": reason,
                        "carried_from_previous": True, "verified_sample": kept,
                        "relevance_summary": _relevance_summary(kept)})
        section["primary"] = dict(previous_old.get("primary") or {})
        section["primary"]["stale"] = True
        return section, [], outcomes
    section = {
        "source_id": sid, "kind": "npm_search", "track": "supply", "status": outcome,
        "stale": True, "stale_reason": reason,
        "primary": {"term": primary_request["term"], "search_total": _unknown(reason),
                    "verified_sample_count": _unknown(reason), "pages_fetched": 0,
                    "pages_available": _unknown(reason), "coverage": _unknown(reason)},
        "alias_probes": [], "verified_sample": [],
        "verified_sample_unknown": reason,
        "relevance_summary": _unknown(reason), "template_copies": _unknown(reason),
    }
    return section, [], outcomes


def _build_wordpress_section(source, requests, run, previous_old):
    sid = source["id"]
    term_results, raw_entries, outcomes = [], [], {}
    merged, seen = [], set()
    blocked = None
    for req in requests:
        if blocked is not None:
            # 403/401 disables the source: do not send further requests to it in this run.
            term_results.append({"term": req["term"], "outcome": "skipped_disabled", "reason": blocked})
            outcomes[req["term"]] = {"outcome": "skipped_disabled", "reason": blocked}
            continue
        outcome, reason, parsed, meta = _request_with_retries(req, source, run)
        if outcome == "403":
            blocked = reason
        outcomes[req["term"]] = {"outcome": outcome, "reason": reason}
        entry = {"term": req["term"], "outcome": outcome}
        if outcome == "ok":
            rows = parsed["verified_sample"]
            entry.update({"search_total": parsed["search_total"], "verified_sample_count": len(rows),
                          "pages_fetched": parsed["pages_fetched"], "pages_available": parsed["pages_available"],
                          "page_size": parsed["page_size"], "themes_returned": parsed["themes_returned"],
                          "deduped_out": parsed["deduped_out"],
                          "coverage": _coverage(len(rows), parsed["search_total"])})
            for row in rows:
                if row["slug"] in seen:
                    continue
                seen.add(row["slug"])
                copy = dict(row)
                copy["_copy_text"] = parsed["copy_texts"].get(row["slug"], "")
                copy["found_in_terms"] = [req["term"]]
                merged.append(copy)
            raw_entries.append({"name": "wordpress-themes--%s" % req["term"], "source_id": sid,
                                "request": req, "meta": meta,
                                "payload": providers.sanitized_wordpress_payload(parsed)})
        else:
            entry["reason"] = reason
        term_results.append(entry)
    ok_terms = [t for t in term_results if t["outcome"] == "ok"]
    failed_terms = [t for t in term_results if t["outcome"] != "ok"]
    if ok_terms:
        copies = detect_copies(merged, "wordpress")
        for row in merged:
            row.pop("_copy_text", None)
        primary_term = (source.get("query") or {}).get("terms", ["glassmorphism"])[0]
        primary_res = next((t for t in term_results if t["term"] == primary_term), term_results[0])
        section = {
            "source_id": sid, "kind": "wordpress_themes", "track": "supply", "status": "ok",
            "stale": bool(failed_terms),
            "stale_reason": ("; ".join("%s: %s" % (t["term"], t.get("reason")) for t in failed_terms) if failed_terms else None),
            "partial_failure": bool(failed_terms),
            "primary_term": primary_term,
            "terms": term_results,
            "search_total": primary_res.get("search_total", _unknown("primary_term_failed")),
            "primary_coverage": primary_res.get("coverage", _unknown("primary_term_failed")),
            "verified_sample_count": len(merged),
            "verified_sample": merged,
            "relevance_summary": _relevance_summary(merged),
            "template_copies": copies,
            "wordpress_downloads_note": "downloaded / active_installs are WordPress.org reported cumulative/current values; they are NOT window downloads and are never added to npm window downloads",
            "rule": "verified_sample is the union of fetched rows across the configured search terms, deduped by slug; search_total is reported per term; never present the sample as the population",
        }
        return section, raw_entries, outcomes
    if previous_old and previous_old.get("verified_sample"):
        kept = [dict(r) for r in previous_old["verified_sample"]]
        for row in kept:
            row["carried_from_previous"] = True
        reason = "; ".join("%s: %s" % (t["term"], t.get("reason")) for t in term_results if t["outcome"] not in ("ok",))
        outcomes_here = sorted(set(t["outcome"] for t in term_results))
        status = outcomes_here[0] if len(outcomes_here) == 1 else "failed"
        section = dict(previous_old)
        old_terms = [dict(t, stale=True, stale_reason=reason) for t in (previous_old.get("terms") or [])]
        section.update({"status": status, "stale": True, "stale_reason": reason,
                        "carried_from_previous": True, "verified_sample": kept,
                        "terms": old_terms or term_results,
                        "relevance_summary": _relevance_summary(kept)})
        return section, [], outcomes
    reason = "; ".join("%s: %s" % (t["term"], t.get("reason")) for t in term_results)
    section = {
        "source_id": sid, "kind": "wordpress_themes", "track": "supply", "status": term_results[0]["outcome"] if term_results else "error",
        "stale": True, "stale_reason": reason, "terms": term_results,
        "search_total": _unknown(reason), "primary_coverage": _unknown(reason),
        "verified_sample_count": _unknown(reason), "verified_sample": [],
        "verified_sample_unknown": reason,
        "relevance_summary": _unknown(reason), "template_copies": _unknown(reason),
        "wordpress_downloads_note": "downloaded / active_installs are WordPress.org reported cumulative/current values; never added to npm window downloads",
    }
    return section, [], outcomes


def _build_producthunt_section(source, requests, run, previous_old):
    sid = source["id"]
    req = requests[0]
    outcome, reason, parsed, meta = _request_with_retries(req, source, run)
    outcomes = {"feed": {"outcome": outcome, "reason": reason}}
    if outcome == "ok":
        rows = parsed["verified_sample"]
        candidates = [r["id"] for r in rows if r["candidate_style_sample"]]
        section = {
            "source_id": sid, "kind": "product_hunt_atom", "track": "new_products", "status": "ok",
            "stale": False, "feed_updated": parsed["feed_updated"],
            "pages_fetched": parsed["pages_fetched"], "pages_available": parsed["pages_available"],
            "entries_in_window": parsed["feed_entries_total_in_window"],
            "deduped_out": parsed["deduped_out"],
            "verified_sample_count": len(rows), "verified_sample": rows,
            "candidates": candidates, "candidate_count": len(candidates),
            "confirmed_adoption": "unknown",
            "candidate_rule": "style keyword match in title+content makes a candidate_style_sample; appearing in the feed does not mean the product adopts the style; confirmed_adoption stays unknown until a human or render check confirms it",
            "feed_window_note": parsed["feed_window_note"],
            "raw_entries": [{"name": "producthunt-feed", "source_id": sid, "request": req,
                             "meta": meta, "payload": providers.sanitized_producthunt_payload(parsed)}],
        }
        return section, section.pop("raw_entries"), outcomes
    if previous_old and previous_old.get("verified_sample"):
        kept = [dict(r) for r in previous_old["verified_sample"]]
        for row in kept:
            row["carried_from_previous"] = True
        section = dict(previous_old)
        section.update({"status": outcome, "stale": True, "stale_reason": reason,
                        "carried_from_previous": True, "verified_sample": kept,
                        "candidates": [r["id"] for r in kept if r.get("candidate_style_sample")],
                        "candidate_count": len([r for r in kept if r.get("candidate_style_sample")])})
        return section, [], outcomes
    section = {
        "source_id": sid, "kind": "product_hunt_atom", "track": "new_products", "status": outcome,
        "stale": True, "stale_reason": reason, "feed_updated": None,
        "pages_fetched": 0, "pages_available": _unknown(reason),
        "entries_in_window": _unknown(reason), "deduped_out": 0,
        "verified_sample_count": _unknown(reason), "verified_sample": [],
        "candidates": [], "candidate_count": _unknown(reason),
        "feed_window_note": "Product Hunt Atom feed is a rolling window of ~50 recent entries; not fetched this run",
    }
    return section, [], outcomes


def _build_downloads_section(source, npm_section, run, previous_old, previous_downloads_lookup):
    sid = source["id"]
    query = source.get("query") or {}
    cap = int(query.get("cap_packages", 20))
    npm_rows = npm_section.get("verified_sample") if isinstance(npm_section, dict) else []
    packages = [r["name"] for r in npm_rows if isinstance(r, dict) and r.get("name")]
    if not packages:
        reason = "npm_sample_unavailable: %s" % (npm_section.get("stale_reason") or npm_section.get("status"))
        return {
            "source_id": sid, "kind": "npm_downloads_point", "track": "downloads", "status": "skipped_no_sample",
            "stale": True, "stale_reason": reason, "window_mode": query.get("window_mode", "last-week"),
            "cap_packages": cap, "requested": 0, "skipped_due_to_cap": 0,
            "rows": [], "row_count": 0, "per_package_sums": {}, "failed": [],
            "rows_unknown": reason,
            "meaning_note": "a download is a fetch (install/download request reported by npm), not a use, not a style adoption, not demand",
            "overlap_rule": "overlapping windows are refused (overlapping_window), never summed; sum_downloads() sums only disjoint windows of one package",
        }, [], {}
    requested = packages[:cap]
    skipped_cap = max(0, len(packages) - len(requested))
    requests = downloads_requests(source, requested)
    rows, failed, raw_entries, outcomes = [], [], [], {}
    for req in requests:
        outcome, reason, parsed, meta = _request_with_retries(req, source, run)
        outcomes[req["package"]] = {"outcome": outcome, "reason": reason}
        if outcome == "ok":
            row = {k: parsed[k] for k in ("id", "package", "downloads", "start", "end", "window", "meaning")}
            rows.append(row)
            single = sum_downloads_one(row)
            row["single_window_sum"] = single["downloads"]
            raw_entries.append({"name": "npm-downloads--%s" % _safe_name(req["package"]), "source_id": sid,
                                "request": req, "meta": meta,
                                "payload": {"package": parsed["package"], "downloads": parsed["downloads"],
                                            "start": parsed["start"], "end": parsed["end"]}})
        else:
            old = previous_downloads_lookup.get(req["package"])
            entry = {"package": req["package"], "outcome": outcome, "reason": reason}
            if old is not None:
                entry["kept_previous"] = old
            rows.append({"id": req["package"], "package": req["package"],
                         "downloads": old["downloads"] if old is not None else _unknown(reason),
                         "start": old.get("start") if old is not None else None,
                         "end": old.get("end") if old is not None else None,
                         "window": old.get("window") if old is not None else None,
                         "stale": True, "stale_reason": reason,
                         "carried_from_previous": old is not None,
                         "meaning": "a download is a fetch (install/download request reported by npm), not a use, not a style adoption, not demand"})
            failed.append(entry)
    per_package_sums = {}
    for row in rows:
        if isinstance(row.get("downloads"), int) and row.get("start"):
            per_package_sums[row["package"]] = sum_downloads_one(row)
    ok_count = len(rows) - len(failed)
    status = "ok" if not failed else ("degraded" if ok_count > 0 else "failed")
    section = {
        "source_id": sid, "kind": "npm_downloads_point", "track": "downloads", "status": status,
        "stale": bool(failed), "stale_reason": "; ".join("%s: %s" % (f["package"], f["reason"]) for f in failed) or None,
        "window_mode": query.get("window_mode", "last-week"),
        "cap_packages": cap, "requested": len(requested), "skipped_due_to_cap": skipped_cap,
        "rows": rows, "row_count": len(rows), "failed": failed,
        "per_package_sums": per_package_sums,
        "sum_rule": "sum_downloads() sums only disjoint windows of one package; overlapping windows raise overlapping_window and are never summed; different packages are never summed together here",
        "overlap_rule": "overlapping weeks must not be summed; sum_downloads refuses with overlapping_window",
        "meaning_note": "a download is a fetch (install/download request reported by npm), not a use, not a style adoption, not demand",
    }
    return section, raw_entries, outcomes


def _safe_name(package):
    """Filesystem-safe raw file name for a package: the scope marker '@' is dropped (a file named
    `...--@scope_name.json` would look like an e-mail address to privacy scanners); '/' -> '__'."""
    cleaned = package.lstrip("@")
    return "".join(ch if (ch.isalnum() or ch in "._-") else "__" for ch in cleaned.replace("/", "__"))


def sum_downloads_one(row):
    from .tables import sum_downloads  # local import to avoid a cycle
    return sum_downloads([{"package": row["package"], "downloads": row["downloads"],
                           "start": row["start"], "end": row["end"]}])


# --- snapshot assembly ------------------------------------------------------------------------

def _raw_entry_to_file(out_dir, entry):
    """Write the sanitized raw payload and return manifest metadata (sha256 of the stored bytes)."""
    payload = entry["payload"]
    # Add a raw schema wrapper so the sanitized raw file is self-describing.
    doc = {"schema": RAW_SCHEMA, "name": entry["name"], "source_id": entry["source_id"],
           "term": entry["request"].get("term"), "package": entry["request"].get("package"),
           "url": entry["request"]["url"], "payload": payload}
    data = (json.dumps(doc, indent=2, sort_keys=True, ensure_ascii=False) + "\n").encode("utf-8")
    rel = "raw/%s.json" % entry["name"]
    path = os.path.join(out_dir, rel)
    digest = hashlib.sha256(data).hexdigest()
    with open(path + ".tmp", "wb") as handle:
        handle.write(data)
    os.replace(path + ".tmp", path)
    meta = dict(entry["meta"])
    meta.update({"name": entry["name"], "file": rel, "sha256": digest, "bytes": len(data),
                 "sanitized": True})
    return meta


def run_fetch(registry_path=None, registry=None, out_dir=None, state_dir=None, previous_dir=None,
              now=None, fetcher=None, sleep=None, clock=None, max_requests=None, period=None,
              run_id=None, disable=None):
    """One online snapshot fetch. Writes snapshot dir (manifest, raw/, sources/, table.json,
    changes vs previous if previous_dir given, ledger.jsonl, report.json) and returns the report."""
    from .registry import load_registry, validate_registry
    from .tables import build_table, diff_snapshots, render_markdown, table_digest
    if registry is None:
        registry = load_registry(registry_path)
    else:
        validate_registry(registry)
    if out_dir is None:
        raise SupplyError("usage", "out_dir is required")
    now = now_fn(now)
    now_iso = now()
    period = period or os.path.basename(os.path.normpath(out_dir))
    run_id = run_id or "run-supply-%s" % now_iso.replace("-", "").replace(":", "")
    fetcher = GuardedFetcher(fetcher or urllib_fetcher, allowed_urls=_UrlMatcher(registry, disable=disable))
    sleep = sleep if sleep is not None else time.sleep
    clock = clock if clock is not None else time.monotonic
    os.makedirs(out_dir, exist_ok=True)
    for sub in ("raw", "sources"):
        os.makedirs(os.path.join(out_dir, sub), exist_ok=True)
    ledger_path = os.path.join(out_dir, "ledger.jsonl")
    if os.path.exists(ledger_path):
        os.remove(ledger_path)
    run = _RunState(run_id, fetcher, sleep, clock, now, out_dir, [], max_requests=max_requests)
    cursor = load_cursor(state_dir)
    previous = _load_previous(previous_dir)
    previous_downloads = (_old_section(previous, "npm-downloads") or {}).get("rows") or []
    previous_downloads_lookup = {r["package"]: r for r in previous_downloads if isinstance(r.get("downloads"), int)}
    sources = sources_by_id(registry)
    plan = plan_requests(registry, state=cursor.get("sources"))
    by_source = {}
    for req in plan:
        by_source.setdefault(req["source_id"], []).append(req)

    disabled_by_flag = set(disable or []) - {s["id"] for s in registry.get("sources", []) if is_fetchable(s)}
    if disabled_by_flag:
        raise SupplyError("usage", "cannot disable unknown or non-fetchable sources: %s" % sorted(disabled_by_flag))
    sections, raw_entries, outcomes, not_fetched, degraded, disabled_403 = {}, [], {}, [], [], []
    for source in registry.get("sources", []):
        sid = source["id"]
        if not is_fetchable(source):
            not_fetched.append({"id": sid, "reason": "authorization_boundary: authorization_scope=%s automated_fetch=%s; never fetched"
                                % (source["authorization_scope"], source["automated_fetch"])})
            sections[sid] = {"source_id": sid, "kind": source["kind"], "track": source["track"],
                             "status": "not_fetched", "enabled": False,
                             "reason": "authorization_boundary: authorization_scope=%s automated_fetch=%s; never fetched"
                                       % (source["authorization_scope"], source["automated_fetch"]),
                             "rows": [], "note": "registered only to document the authorization boundary; no request is ever made"}
            continue
        if not source.get("enabled", False) or sid in (disable or set()):
            reason = "registry_disabled" if not source.get("enabled", False) else "disabled_by_flag"
            degraded.append({"source": sid, "reason": reason})
            old = _old_section(previous, sid)
            if old is not None:
                kept = dict(old)
                kept.update({"status": "skipped_disabled", "stale": True, "stale_reason": reason, "carried_from_previous": True})
                sections[sid] = kept
            else:
                sections[sid] = {"source_id": sid, "kind": source["kind"], "track": source["track"],
                                 "status": "skipped_disabled", "stale": True, "stale_reason": reason,
                                 "verified_sample": [], "verified_sample_count": _unknown(reason)}
            continue
        if cursor["sources"].get(sid, {}).get("enabled") is False:
            reason = "disabled_%s" % (cursor["sources"][sid].get("disabled_reason") or "403")
            degraded.append({"source": sid, "reason": reason})
            old = _old_section(previous, sid)
            if old is not None:
                kept = dict(old)
                kept.update({"status": "skipped_disabled", "stale": True, "stale_reason": reason, "carried_from_previous": True})
                sections[sid] = kept
            else:
                sections[sid] = {"source_id": sid, "kind": source["kind"], "track": source["track"],
                                 "status": "skipped_disabled", "stale": True, "stale_reason": reason,
                                 "verified_sample": [], "verified_sample_count": _unknown(reason)}
            continue
        requests = by_source.get(sid, [])
        if sid in (disable or set()):
            requests = []  # disabled_by_flag is handled above; defensive
        if source["kind"] == "npm_search":
            section, raw, outs = _build_npm_section(source, requests, run, _old_section(previous, sid))
        elif source["kind"] == "wordpress_themes":
            section, raw, outs = _build_wordpress_section(source, requests, run, _old_section(previous, sid))
        elif source["kind"] == "product_hunt_atom":
            section, raw, outs = _build_producthunt_section(source, requests, run, _old_section(previous, sid))
        else:
            section, raw, outs = {"source_id": sid, "status": "skipped", "stale": True}, [], {}
        sections[sid] = section
        raw_entries.extend(raw)
        outcomes[sid] = outs
        if section.get("status") in ("403", "429", "empty_202", "structure_drift", "error", "failed", "degraded", "skipped_disabled") \
                or section.get("partial_failure"):
            degraded.append({"source": sid, "reason": section.get("stale_reason") or section.get("status")})
        if any(o.get("outcome") == "403" for o in outs.values()):
            state = cursor["sources"].setdefault(sid, {})
            state.update({"enabled": False, "disabled_reason": "403", "disabled_at": now_iso})
            disabled_403.append(sid)
        elif any(o.get("outcome") == "budget_exhausted" for o in outs.values()):
            degraded.append({"source": sid, "reason": "budget_exhausted"})
    # downloads track: needs the npm verified sample (fresh or carried over).
    dl_source = downloads_source(registry)
    if dl_source is not None:
        sid = dl_source["id"]
        if not is_fetchable(dl_source) or not dl_source.get("enabled", False) or \
                cursor["sources"].get(sid, {}).get("enabled") is False or sid in (disable or set()):
            reason = ("registry_disabled" if not dl_source.get("enabled", False)
                      else ("disabled_by_flag" if sid in (disable or set()) else "disabled"))
            degraded.append({"source": sid, "reason": reason})
            old = _old_section(previous, sid)
            if old is not None:
                kept = dict(old)
                kept.update({"status": "skipped_disabled", "stale": True, "stale_reason": reason, "carried_from_previous": True})
                sections[sid] = kept
            else:
                sections[sid] = {"source_id": sid, "kind": "npm_downloads_point", "track": "downloads",
                                 "status": "skipped_disabled", "stale": True, "stale_reason": reason,
                                 "rows": [], "row_count": _unknown(reason), "skipped_due_to_cap": 0}
        else:
            section, raw, outs = _build_downloads_section(dl_source, sections.get("npm-search") or {}, run,
                                                          _old_section(previous, sid), previous_downloads_lookup)
            sections[sid] = section
            raw_entries.extend(raw)
            outcomes[sid] = outs
            failed_outs = [o for o in outs.values() if o.get("outcome") != "ok"]
            if failed_outs:
                degraded.append({"source": sid, "reason": section.get("stale_reason") or "degraded"})
            if any(o.get("outcome") == "403" for o in outs.values()):
                state = cursor["sources"].setdefault(sid, {})
                state.update({"enabled": False, "disabled_reason": "403", "disabled_at": now_iso})
                disabled_403.append(sid)
    if state_dir:
        save_cursor(state_dir, cursor, now_iso)

    # raw files + manifest entries
    raw_manifest = []
    for entry in raw_entries:
        raw_manifest.append(_raw_entry_to_file(out_dir, entry))
    raw_manifest.sort(key=lambda m: m["name"])
    for sid, section in sections.items():
        atomic_write_json(os.path.join(out_dir, "sources", sid + ".json"), section)

    table = build_table(registry, sections, period=period, fetched_at=now_iso)
    atomic_write_json(os.path.join(out_dir, "table.json"), table)

    ledger_rows = run.ledger_rows
    budget = {
        "requests_used": len(ledger_rows),
        "bytes_used": sum(int(r.get("bytes") or 0) for r in ledger_rows),
        "tokens": sum(int(r.get("tokens") or 0) for r in ledger_rows),
        "cost_usd": sum(float(r.get("cost_usd") or 0.0) for r in ledger_rows),
        "human_minutes": sum(float(r.get("human_minutes") or 0.0) for r in ledger_rows),
        "model_calls": 0,
        "budget_exhausted": any(r.get("outcome") == "budget_exhausted" for r in ledger_rows),
    }
    manifest = {
        "schema": SNAPSHOT_SCHEMA,
        "issue": 144,
        "period": period,
        "fetched_at": now_iso,
        "run_id": run_id,
        "registry": portable_path(registry_path) if registry_path else "inline",
        "registry_sha256": registry_digest(registry),
        "protocol_sha256": taste.protocol_sha256(),
        "tracks": list(table["tracks"].keys()),
        "sources": {
            sid: {"kind": sections[sid].get("kind"), "track": sections[sid].get("track"),
                  "status": sections[sid].get("status"), "stale": bool(sections[sid].get("stale"))}
            for sid in sorted(sections)
        },
        "raw": raw_manifest,
        "not_fetched": not_fetched,
        "degraded": degraded,
        "disabled_403": disabled_403,
        "outcomes": outcomes,
        "ledger": {"rows": len(ledger_rows), "bytes": budget["bytes_used"], "tokens": budget["tokens"],
                   "cost_usd": budget["cost_usd"], "human_minutes": budget["human_minutes"]},
        "table_digest": table_digest(table),
        "network_calls": len(ledger_rows),
    }
    manifest["snapshot_digest"] = _snapshot_digest(manifest, sections, raw_manifest)
    atomic_write_json(os.path.join(out_dir, "manifest.json"), manifest)

    changes = None
    if previous_dir:
        changes = diff_snapshots(previous_dir, out_dir, fetched_at=now_iso)
        atomic_write_json(os.path.join(out_dir, "changes.json"), changes)
        md = render_markdown(changes)
        with open(os.path.join(out_dir, "changes.md"), "w", encoding="utf-8") as handle:
            handle.write(md)
    report = {
        "schema": REPORT_SCHEMA, "issue": 144, "period": period, "fetched_at": now_iso,
        "offline": False, "snapshot_dir": portable_path(out_dir),
        "snapshot_digest": manifest["snapshot_digest"], "table_digest": manifest["table_digest"],
        "counts": _counts(table),
        "sources": manifest["sources"], "degraded": degraded, "not_fetched": not_fetched,
        "disabled_403": disabled_403, "budget": budget, "backoffs": run.backoffs,
        "changes_digest": changes["changes_digest"] if changes else None,
        "limits": _limits(),
    }
    report["report_digest"] = canonical_digest(report)
    atomic_write_json(os.path.join(out_dir, "report.json"), report)
    return report


def _plan_urls(registry):
    """Membership test for every URL a fetch may request (including per-package downloads,
    which depend on the npm sample and are matched by the template shape)."""
    return _UrlMatcher(registry)


class _UrlMatcher:
    """Membership test for the fetch plan: exact URLs plus the npm download template pattern."""

    def __init__(self, registry, disable=None):
        disable = set(disable or [])
        self.exact = set(req["url"] for req in plan_requests(registry) if req["source_id"] not in disable)
        self.downloads = downloads_source(registry)
        self.download_allowed = bool(self.downloads and is_fetchable(self.downloads)
                                     and self.downloads.get("enabled", False) and self.downloads.get("id") not in disable)
        self.download_prefix = None
        if self.download_allowed:
            template = (self.downloads.get("query") or {}).get("url_template") or \
                "https://api.npmjs.org/downloads/point/last-week/{package_encoded}"
            self.download_prefix = template.split("{package_encoded}")[0]

    def __contains__(self, url):
        if url in self.exact:
            return True
        if self.download_prefix and url.startswith(self.download_prefix):
            rest = url[len(self.download_prefix):]
            if not rest or ".." in rest or "?" in rest or "#" in rest:
                return False
            name = urllib.parse.unquote(rest)
            # a public npm package name: name | @scope/name
            return re.match(r"^(?:@[a-z0-9][a-z0-9._~-]*/)?[a-z0-9][a-z0-9._~-]*$", name, re.IGNORECASE) is not None
        return False


def _snapshot_digest(manifest, sections, raw_manifest):
    doc = {
        "manifest": {k: manifest[k] for k in ("schema", "period", "fetched_at", "registry_sha256",
                                               "protocol_sha256", "sources", "not_fetched", "degraded",
                                               "raw", "table_digest")},
        "sections": {sid: sections[sid] for sid in sorted(sections)},
        "raw": [{"name": r["name"], "sha256": r["sha256"], "bytes": r["bytes"]} for r in raw_manifest],
    }
    return canonical_digest(doc)


def _counts(table):
    supply = table["tracks"]["supply"]
    downloads = table["tracks"]["downloads"]
    products = table["tracks"]["new_products"]
    npm = supply.get("npm_search", {})
    wp = supply.get("wordpress_themes", {})
    dl = downloads.get("npm", {})
    ph = products.get("producthunt_feed", {})
    return {
        "supply": {
            "npm_verified_sample": npm.get("verified_sample"),
            "npm_search_total": npm.get("search_total"),
            "npm_coverage": npm.get("coverage"),
            "wordpress_verified_sample": wp.get("verified_sample"),
            "wordpress_terms": {t["term"]: t.get("search_total") for t in wp.get("terms", [])},
        },
        "downloads": {"npm_requested": dl.get("requested"), "npm_ok": dl.get("ok_count"),
                      "npm_skipped_due_to_cap": dl.get("skipped_due_to_cap")},
        "new_products": {"feed_entries_in_window": ph.get("entries_in_window"),
                         "candidates": ph.get("candidate_count")},
    }


def _limits():
    return [
        "Three tracks (supply, downloads, new_products) are tracked separately and never summed together.",
        "npm search total is the API-reported fuzzy match total; the verified sample is only the top N rows fetched (coverage = verified/search_total). Search ranking bias applies.",
        "A download is a fetch (install/download request reported by npm), not a use, not a style adoption, not demand. Overlapping download windows are refused, never summed. WordPress downloaded/active_installs are cumulative/current values and never added to npm window downloads.",
        "Product Hunt Atom feed is a rolling window (~50 recent entries, best category), not a complete census -> feed miss; appearance in the feed does not mean a product adopts the style; confirmed_adoption stays unknown.",
        "Awwwards is registered as curated_only / not_allowed, enabled=false and never fetched.",
        "Base supply makes zero model calls; tokens=0, cost_usd=0.0, human_minutes=0; the CLI installs no background task.",
    ]
