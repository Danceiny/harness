#!/usr/bin/env python3
"""Taste RSI T07 (#147): signal validation, lookahead refusal, freshness and series helpers.

A signal is a named, sourced input to `table.assess`. It carries its provenance so every
judgment cell can be traced back to the original window and record:

  metric, dimension, evidence_kind, source, source_version, unit,
  collected_at (RFC 3339), window ({start, end} or {years: [...]}),
  value (number or {"unknown": reason}) OR series ([{year, value, window, collected_at,
  record_id, snapshot_path, coverage?, evidence_refs?}, ...]),
  coverage, uncertainty, counter_evidence, evidence_refs,
  optional: id, snapshot_path, region, audience, event_at, status,
  freshness_ttl_seconds, source_max_age_seconds, calibrated, generalizable_to_key, detail, notes

Stdlib only, Python 3.9 compatible, no network, no wall clock.
"""
from __future__ import annotations

import trend_protocol as tp


def _require(condition, code, message, where=None):
    if not condition:
        raise tp.TrendError(code, message, where)


def validate_key(key):
    """Validate the trend key {style, audience, region, window}; return normalized copy."""
    _require(isinstance(key, dict), "invalid_key", "key must be an object {style, audience, region, window}")
    for field in ("style", "audience", "region", "window"):
        _require(field in key, "invalid_key", "key is missing %r" % (field,))
    for field in ("style", "audience", "region"):
        _require(
            isinstance(key.get(field), str) and bool(key[field].strip()),
            "invalid_key",
            "key.%s must be a non-empty string" % (field,),
        )
    start, end = tp.window_years(key["window"], where="key.window")
    return {
        "style": key["style"].strip(),
        "audience": key["audience"].strip(),
        "region": key["region"].strip(),
        "window": key["window"],
        "window_start_year": start,
        "window_end_year": end,
    }


def key_years(key):
    return set(range(key["window_start_year"], key["window_end_year"] + 1))


def _check_instant_window(value, field, where):
    _require(
        isinstance(value, dict) and ("start" in value or "end" in value or "years" in value),
        "invalid_signal",
        "signal %s must be an object with start/end or years" % (field,),
        where,
    )
    if "start" in value:
        tp.parse_instant(value["start"], where="%s.window.start" % (where,))
    if "end" in value:
        tp.parse_instant(value["end"], where="%s.window.end" % (where,))
    if "years" in value:
        _require(
            isinstance(value["years"], list) and all(isinstance(y, int) and not isinstance(y, bool) for y in value["years"]),
            "invalid_signal",
            "signal window.years must be a list of integers",
            where,
        )


def _point_year(point, where):
    if "year" in point:
        _require(
            isinstance(point["year"], int) and not isinstance(point["year"], bool),
            "invalid_signal",
            "series point year must be an integer",
            where,
        )
        return point["year"]
    window = point.get("window")
    if isinstance(window, dict) and isinstance(window.get("start"), str) and len(window["start"]) >= 4:
        return int(window["start"][:4])
    raise tp.TrendError("invalid_signal", "series point has neither year nor window.start", where)


def _lookahead_check_instant(value, now, what, where):
    if value is None:
        return
    instant = tp.parse_instant(value, where=where)
    if instant > now:
        raise tp.TrendError(
            "lookahead_refused",
            "%s %s is after now %s" % (what, value, now.isoformat().replace("+00:00", "Z")),
            where,
        )


def _lookahead_check_window(window, now, where):
    if not isinstance(window, dict):
        return
    if "end" in window:
        instant = tp.parse_instant(window["end"], where="%s.window.end" % (where,))
        if instant > now:
            raise tp.TrendError(
                "lookahead_refused",
                "window.end %s is after now %s" % (window["end"], now.isoformat().replace("+00:00", "Z")),
                where,
            )


def _allowed_kinds(protocol):
    return protocol.get("evidence_kinds", {}).get("allowed", {})


def validate_signal(signal, protocol, now, index):
    """Validate one signal, refuse lookahead, derive series-level fields.

    Returns a normalized copy. Raises TrendError with a named code:
      invalid_signal, lookahead_refused, evidence_kind_not_allowed, unknown_dimension.
    """
    where = "signals[%d]" % (index,)
    _require(isinstance(signal, dict), "invalid_signal", "signal must be an object", where)
    sid = signal.get("id") or signal.get("metric") or ("signal-%d" % index)
    where = "%s(%s)" % (where, sid)

    dimension = signal.get("dimension")
    _require(
        dimension in tp.DIMENSIONS or dimension == "context",
        "unknown_dimension",
        "dimension %r is not one of the nine dimensions or context" % (dimension,),
        where,
    )
    kind = signal.get("evidence_kind")
    allowed = _allowed_kinds(protocol)
    allowed_for_dim = allowed.get("context" if dimension == "context" else dimension, [])
    _require(
        kind in allowed_for_dim,
        "evidence_kind_not_allowed",
        "evidence_kind %r is not allowed for dimension %r (allowed: %r)" % (kind, dimension, allowed_for_dim),
        where,
    )

    for field in ("metric", "source", "source_version", "unit"):
        _require(
            isinstance(signal.get(field), str) and bool(signal[field].strip()),
            "invalid_signal",
            "signal.%s must be a non-empty string" % (field,),
            where,
        )

    collected_at = signal.get("collected_at")
    _require(isinstance(collected_at, str) or signal.get("series") is not None, "invalid_signal",
             "signal.collected_at is required", where)
    if collected_at is not None:
        collected = tp.parse_instant(collected_at, where=where + ".collected_at")
        _lookahead_check_instant(collected_at, now, "collected_at", where)

    window = signal.get("window")
    if window is not None or signal.get("series") is None:
        _check_instant_window(window, "window", where)
        _lookahead_check_window(window, now, where)
    else:
        window = {"years": []}

    event_at = signal.get("event_at")
    if event_at is not None:
        event = tp.parse_instant(event_at, where=where + ".event_at")
        _lookahead_check_instant(event_at, now, "event_at", where)
        if event > collected:
            raise tp.TrendError(
                "invalid_signal",
                "event_at %s is after collected_at %s" % (event_at, collected_at),
                where,
            )

    coverage = signal.get("coverage")
    _require(
        isinstance(coverage, dict) and bool(coverage),
        "invalid_signal",
        "signal.coverage is required (e.g. {days_present: 30, days_expected: 30} or {unknown: reason})",
        where,
    )
    uncertainty = signal.get("uncertainty")
    _require(isinstance(uncertainty, dict), "invalid_signal", "signal.uncertainty is required", where)
    counter = signal.get("counter_evidence")
    _require(isinstance(counter, list) and all(isinstance(c, str) for c in counter), "invalid_signal",
             "signal.counter_evidence must be a list of strings", where)
    refs = signal.get("evidence_refs")
    _require(isinstance(refs, list) and all(isinstance(r, str) for r in refs), "invalid_signal",
             "signal.evidence_refs must be a list of strings", where)

    status = signal.get("status")
    if status is not None:
        _require(status in tp.CELL_STATUSES, "invalid_signal", "signal.status %r is not a cell status" % (status,), where)

    series = signal.get("series")
    normalized_series = None
    if series is not None:
        _require(isinstance(series, list) and len(series) > 0, "invalid_signal",
                 "signal.series must be a non-empty list when present", where)
        normalized_series = []
        for pindex, point in enumerate(series):
            pwhere = "%s.series[%d]" % (where, pindex)
            _require(isinstance(point, dict), "invalid_signal", "series point must be an object", pwhere)
            year = _point_year(point, pwhere)
            pcollected = point.get("collected_at")
            _require(isinstance(pcollected, str), "invalid_signal", "series point collected_at is required", pwhere)
            tp.parse_instant(pcollected, where=pwhere + ".collected_at")
            _lookahead_check_instant(pcollected, now, "series point collected_at", pwhere)
            pwindow = point.get("window")
            _check_instant_window(pwindow, "window", pwhere)
            _lookahead_check_window(pwindow, now, pwhere)
            event = point.get("event_at")
            if event is not None:
                _lookahead_check_instant(event, now, "series point event_at", pwhere)
            value = point.get("value")
            _require(value is not None, "invalid_signal", "series point value is required (number or {unknown})", pwhere)
            normalized_series.append({
                "year": year,
                "_year": year,
                "value": value,
                "window": pwindow,
                "collected_at": pcollected,
                "record_id": point.get("record_id"),
                "snapshot_path": point.get("snapshot_path") or signal.get("snapshot_path"),
                "record_path": point.get("record_path"),
                "source_id": point.get("source_id"),
                "source_version": point.get("source_version"),
                "coverage": point.get("coverage") or coverage,
                "evidence_refs": point.get("evidence_refs") or refs,
            })
        # sort deterministically by year then collected_at
        normalized_series.sort(key=lambda p: (p["year"], p["collected_at"]))
        # signal-level fields default from series
        if collected_at is None:
            collected_at = max(p["collected_at"] for p in normalized_series)
        if window is None or window == {"years": []}:
            years = sorted({p["_year"] for p in normalized_series})
            window = {"years": years}
        if not refs:
            refs = [p["record_id"] for p in normalized_series if p.get("record_id")]
    else:
        value = signal.get("value")
        _require(value is not None, "invalid_signal", "signal needs a numeric value, {unknown: reason} or a series", where)

    out = {
        "id": sid,
        "metric": signal["metric"],
        "dimension": dimension,
        "evidence_kind": kind,
        "source": signal["source"],
        "source_version": signal["source_version"],
        "unit": signal["unit"],
        "unit_scale": signal.get("unit_scale"),
        "value": signal.get("value"),
        "series": normalized_series,
        "collected_at": collected_at,
        "event_at": event_at,
        "window": window,
        "coverage": coverage,
        "uncertainty": uncertainty,
        "counter_evidence": list(counter),
        "evidence_refs": list(refs),
        "snapshot_path": signal.get("snapshot_path"),
        "region": signal.get("region"),
        "audience": signal.get("audience"),
        "status": status,
        "freshness_ttl_seconds": signal.get("freshness_ttl_seconds"),
        "source_max_age_seconds": signal.get("source_max_age_seconds"),
        "calibrated": signal.get("calibrated"),
        "generalizable_to_key": signal.get("generalizable_to_key"),
        "detail": signal.get("detail") if isinstance(signal.get("detail"), dict) else {},
        "notes": signal.get("notes"),
    }
    out["freshness"] = tp.freshness_of(
        collected_at,
        now,
        tp.ttl_for(out["metric"], protocol, declared=out["freshness_ttl_seconds"],
                   source_max_age=out["source_max_age_seconds"]),
    )
    return out


def normalize_signals(signals, protocol, now):
    """Validate a list of signals against the frozen protocol and `now`; return sorted list."""
    _require(isinstance(signals, list), "invalid_signals", "signals must be a list")
    normalized = []
    for index, signal in enumerate(signals):
        normalized.append(validate_signal(signal, protocol, now, index))
    normalized.sort(key=lambda s: (s["dimension"], s["metric"], s["source"], s["id"]))
    return normalized


def series_points(signal, years):
    """Numeric series points inside the key window years, in year order.

    Returns (points, unknown_points) where each point is {year, value, window, collected_at,
    record_id, snapshot_path, record_path, coverage}.
    """
    pts = []
    unknown_pts = []
    for point in signal.get("series") or []:
        if point["year"] not in years:
            continue
        num = tp.as_number(point["value"])
        if num is None:
            unknown_pts.append(point)
        else:
            pts.append(dict(point, numeric=num))
    pts.sort(key=lambda p: (p["year"], p["collected_at"]))
    return pts, unknown_pts


def relative_change_pct(first, last):
    """(last - first) / first * 100, or None when first is not positive."""
    if first is None or last is None or first <= 0:
        return None
    return (last - first) / first * 100.0


def direction_of(pct, flat_band):
    """rising / falling / flat from a relative change percent and the flat band."""
    if pct is None:
        return "flat"
    if pct >= flat_band:
        return "rising"
    if pct <= -flat_band:
        return "falling"
    return "flat"


def status_from_series(points, flat_band):
    """Latest-step direction from numeric points; ('unknown', None) when fewer than 1 point."""
    if not points:
        return "unknown", None
    if len(points) == 1:
        return "flat", None
    first = points[0]["numeric"]
    last = points[-1]["numeric"]
    pct = relative_change_pct(first, last)
    step_pct = None
    if len(points) >= 2:
        prev = points[-2]["numeric"]
        step_pct = relative_change_pct(prev, last)
    latest_dir = direction_of(step_pct, flat_band) if step_pct is not None else "flat"
    return latest_dir, step_pct
