#!/usr/bin/env python3
"""Taste RSI T07 (#147): build the nine dimension cells from validated signals.

Each cell is fully explainable: status, value (number or {"unknown": reason}), unit, source,
source_version, window (raw window of the evidence), coverage, freshness, uncertainty,
counter_evidence, evidence_refs and the underlying records (record id, snapshot path, raw window).

Rules:
- Missing input -> {"unknown": reason} and status unknown; never 0; never inferred from another
  dimension (width: evidence_kind is enforced in signals.validate_signal, so a supply signal in
  the demand dimension is refused before a cell is built).
- Stale input (age > TTL) is not used for the current verdict: a cell whose admissible signals
  are all stale has status "stale" and value {"unknown": "stale: ..."}.
- Insufficient coverage (days_present < days_expected, years_present < years_expected, or fewer
  than two numeric points in a series) -> status "insufficient".
- Scalar fatigue/templating/differentiation/recognition/exposure measurements report status
  "flat" (a measured level, not a direction) plus a `level` (low/medium/high).

Standard library only, Python 3.9 compatible, no network, no wall clock.
"""
from __future__ import annotations

import trend_protocol as tp
import signals as sig


DIMENSION_ZH = {
    "stock": "存量",
    "new": "新增",
    "momentum": "动量",
    "demand": "需求",
    "recognition": "认可",
    "exposure": "暴露",
    "fatigue": "疲劳",
    "templating": "模板化",
    "differentiation": "差异性",
}

# When a dimension has no admissible signal at all, the reason names the missing source/hook.
# Supply is never demand: T04 supply signals feed new/templating/stock, never demand.
MISSING_REASONS = {
    "stock": "no stock evidence; source_missing: T02 usage/stock series",
    "new": "no new evidence; source_missing: T04 supply (npm/WordPress/Product Hunt) or T02 GitHub search",
    "momentum": "no momentum evidence; source_missing: T02/T04 two numeric series points",
    "demand": "no demand evidence; source_missing: T04/T06/T08 (supply, render and exposure are not demand)",
    "recognition": "no recognition evidence; source_missing: T09 independent judge/recognition",
    "exposure": "no exposure measurement; source_missing: T08 exposure/preference",
    "fatigue": "no calibrated fatigue measurement; source_missing: T05 calibrated labels (leads only)",
    "templating": "no templating measure; source_missing: T04 supply (template sameness)",
    "differentiation": "no differentiation measure; source_missing: T06 render/differentiation",
}


def _json_num(value):
    """Round floats to 6 decimals for stable deterministic output; keep ints and None."""
    if isinstance(value, float):
        return round(value, 6)
    return value


def _records_for(signal, points=None, used_value=None):
    """Underlying records for traceability: record id -> snapshot path -> raw window."""
    records = []
    if points:
        for point in points:
            records.append({
                "record_id": point.get("record_id"),
                "snapshot_path": point.get("snapshot_path"),
                "record_path": point.get("record_path"),
                "raw_window": point.get("window"),
                "collected_at": point.get("collected_at"),
                "source": point.get("source_id") or signal["source"],
                "source_version": point.get("source_version") or signal["source_version"],
                "value": point.get("numeric", point.get("value")),
            })
    if not records:
        records.append({
            "record_id": (signal.get("evidence_refs") or [None])[0] or signal.get("id"),
            "snapshot_path": signal.get("snapshot_path"),
            "record_path": None,
            "raw_window": signal.get("window"),
            "collected_at": signal.get("collected_at"),
            "source": signal["source"],
            "source_version": signal["source_version"],
            "value": used_value if used_value is not None else signal.get("value"),
        })
    return records


def _merge_window(signals):
    """Raw window covering every used signal: start/end instants and years."""
    starts, ends, years = [], [], set()
    for s in signals:
        w = s.get("window") or {}
        if w.get("start"):
            starts.append(w["start"])
        if w.get("end"):
            ends.append(w["end"])
        for y in w.get("years") or []:
            years.add(y)
    out = {}
    if starts:
        out["start"] = min(starts)
    if ends:
        out["end"] = max(ends)
    if years:
        out["years"] = sorted(years)
    return out


def _merge_coverage(signals, points=None):
    """Combine coverage dicts: unknown if any is unknown-only, else sums of present/expected."""
    present = 0
    expected = 0
    saw_count = False
    unknown_reasons = []
    sources = []
    for s in signals:
        cov = s.get("coverage") or {}
        if tp.is_unknown(cov):
            unknown_reasons.append(cov["unknown"])
            continue
        if "days_present" in cov and "days_expected" in cov:
            present += cov["days_present"]
            expected += cov["days_expected"]
            saw_count = True
        if "years_present" in cov and "years_expected" in cov:
            present += cov["years_present"]
            expected += cov["years_expected"]
            saw_count = True
        for key in ("unknown", "notes"):
            if key in cov:
                sources.append({key: cov[key]})
    if points:
        for p in points:
            cov = p.get("coverage") or {}
            if "days_present" in cov and "days_expected" in cov:
                present += cov["days_present"]
                expected += cov["days_expected"]
                saw_count = True
    if saw_count:
        out = {"days_present": present, "days_expected": expected}
        if expected and present < expected:
            out["complete"] = False
        else:
            out["complete"] = True
        return out
    if unknown_reasons:
        return tp.unknown(unknown_reasons[0])
    return tp.unknown("coverage_not_reported")


def _merge_freshness(signals):
    if not signals:
        return {"collected_at": None, "age_seconds": None, "stale": True, "ttl_seconds": None}
    # the least fresh (oldest) signal governs: if it is stale, the cell cannot claim freshness
    oldest = max(signals, key=lambda s: s["freshness"]["age_seconds"])
    fresh = oldest["freshness"]
    return {
        "collected_at": fresh["collected_at"],
        "age_seconds": fresh["age_seconds"],
        "stale": fresh["stale"],
        "ttl_seconds": fresh["ttl_seconds"],
        "all_stale": all(s["freshness"]["stale"] for s in signals),
        "any_stale": any(s["freshness"]["stale"] for s in signals),
    }


def _merge_uncertainty(signals, level, reason):
    levels = [s.get("uncertainty", {}).get("level", "medium") for s in signals]
    order = {"low": 0, "medium": 1, "high": 2}
    worst = max(levels, key=lambda l: order.get(l, 1)) if levels else "medium"
    if order.get(level, 1) > order.get(worst, 1):
        worst = level
    reasons = [reason]
    for s in signals:
        r = s.get("uncertainty", {}).get("reason")
        if r and r not in reasons:
            reasons.append(r)
    return {"level": worst, "reason": "; ".join(reasons)}


def _coverage_problem(signals, points=None):
    """Return a reason string when coverage is insufficient, else None."""
    for s in signals:
        cov = s.get("coverage") or {}
        if "days_present" in cov and "days_expected" in cov and cov["days_present"] < cov["days_expected"]:
            return "insufficient_coverage: days_present %s < days_expected %s" % (cov["days_present"], cov["days_expected"])
        if "years_present" in cov and "years_expected" in cov and cov["years_present"] < cov["years_expected"]:
            return "insufficient_coverage: years_present %s < years_expected %s" % (cov["years_present"], cov["years_expected"])
    if points:
        for p in points:
            cov = p.get("coverage") or {}
            if "days_present" in cov and "days_expected" in cov and cov["days_present"] < cov["days_expected"]:
                return "insufficient_coverage: days_present %s < days_expected %s" % (cov["days_present"], cov["days_expected"])
    return None


def _admissible(dimension, all_signals, key):
    """Signals for this dimension whose declared region/audience match the key (when declared)."""
    used, excluded = [], []
    for s in all_signals:
        if s["dimension"] != dimension:
            continue
        if s.get("region") and key["region"] != "global" and s["region"] != key["region"]:
            excluded.append({"signal": s["id"], "reason": "region_mismatch: %s != %s" % (s["region"], key["region"])})
            continue
        if s.get("audience") and s["audience"] != key["audience"]:
            excluded.append({"signal": s["id"], "reason": "audience_mismatch: %s != %s" % (s["audience"], key["audience"])})
            continue
        used.append(s)
    return used, excluded


def _empty_cell(dimension, reason, key, excluded=None, uncertainty_level="medium"):
    return {
        "dimension": dimension,
        "zh": DIMENSION_ZH[dimension],
        "status": "unknown",
        "value": tp.unknown(reason),
        "unit": None,
        "source": None,
        "sources": [],
        "source_version": None,
        "window": {"years": list(range(key["window_start_year"], key["window_end_year"] + 1))},
        "coverage": tp.unknown("no_admissible_signal"),
        "freshness": {"collected_at": None, "age_seconds": None, "stale": False, "ttl_seconds": None},
        "uncertainty": {"level": uncertainty_level, "reason": reason},
        "counter_evidence": [],
        "evidence_refs": [],
        "records": [],
        "excluded_signals": excluded or [],
    }


def _source_fields(signals):
    sources = []
    versions = []
    for s in signals:
        if s["source"] not in sources:
            sources.append(s["source"])
        if s["source_version"] not in versions:
            versions.append(s["source_version"])
    return " + ".join(sources), sources, (" + ".join(versions) if versions else None)


def _finish(dimension, key, status, value, unit, signals, points, coverage, freshness, uncertainty,
            counter, refs, details, level=None, excluded=None):
    source, sources, source_version = _source_fields(signals)
    cell = {
        "dimension": dimension,
        "zh": DIMENSION_ZH[dimension],
        "status": status,
        "value": value,
        "unit": unit,
        "source": source,
        "sources": sources,
        "source_version": source_version,
        "window": _merge_window(signals),
        "coverage": coverage,
        "freshness": {k: freshness[k] for k in ("collected_at", "age_seconds", "stale", "ttl_seconds")},
        "uncertainty": uncertainty,
        "counter_evidence": counter,
        "evidence_refs": refs,
        "records": _records_for(signals[0], points) if points else [],
        "excluded_signals": excluded or [],
    }
    if len(signals) > 1:
        for s in signals[1:]:
            cell["records"].extend(_records_for(s))
    if level is not None:
        cell["level"] = level
    if details:
        cell["details"] = details
    return cell


def stock_level(percent_value, protocol):
    """low / medium / high / ubiquitous from thresholds.stock_level_percent."""
    if percent_value is None:
        return None
    bands = protocol.get("thresholds", {}).get("stock_level_percent", {})
    if "ubiquitous_from" in bands and percent_value >= bands["ubiquitous_from"]:
        return "ubiquitous"
    if percent_value >= bands.get("high_from", 20.0):
        return "high"
    if percent_value >= bands.get("medium_from", 5.0):
        return "medium"
    return "low"


def _level_for_metric(dim, numeric, protocol):
    th = protocol.get("thresholds", {})
    if dim == "recognition":
        return "high" if numeric >= th.get("recognition_high_from", 0.75) else "low"
    if dim == "templating":
        return "high" if numeric >= th.get("templating_high_from", 0.5) else "low"
    if dim == "differentiation":
        return "low" if numeric <= th.get("differentiation_low_below", 0.3) else "high"
    if dim == "fatigue":
        return "high" if numeric >= th.get("fatigue_elevated_from", 0.5) else "low"
    return "medium"


def build_series_cell(dimension, all_signals, key, protocol, points_min=2):
    """Stock / new (and explicit momentum) from series or scalar values."""
    flat_band = protocol["thresholds"]["flat_band_pct"]
    used, excluded = _admissible(dimension, all_signals, key)
    if not used:
        return _empty_cell(dimension, MISSING_REASONS[dimension], key, excluded), {"signals": [], "points": [], "pct": None}

    fresh = [s for s in used if not s["freshness"]["stale"]]
    stale = [s for s in used if s["freshness"]["stale"]]
    if not fresh:
        freshness = _merge_freshness(used)
        counter = ["stale: every %s signal is older than its freshness TTL at now" % (dimension,)]
        cell = _finish(
            dimension, key, "stale",
            tp.unknown("stale: %s observations collected before the freshness TTL" % (dimension,)),
            used[0]["unit"], used, None, _merge_coverage(used), freshness,
            _merge_uncertainty(used, "high", "stale observations cannot support a current verdict"),
            counter, _refs(used), {"reason": "stale"}, excluded=excluded,
        )
        return cell, {"signals": used, "points": [], "pct": None}

    # choose a series signal: prefer series, then scalar
    series_signals = [s for s in fresh if s.get("series")]
    chosen = series_signals[0] if series_signals else fresh[0]
    years = _key_years(key)
    counter = []
    if stale:
        counter.append("stale_signal_ignored: " + ",".join(s["id"] for s in stale))
    counter.extend(chosen.get("counter_evidence") or [])

    if chosen.get("series"):
        points, unknown_pts = sig.series_points(chosen, years)
        unknown_desc = ",".join("%s(%s)" % (p["year"], p["value"].get("unknown")) for p in unknown_pts)
        if unknown_pts:
            counter.append("unknown_points: " + unknown_desc)
        problem = _coverage_problem([chosen], points)
        if unknown_pts and not problem:
            # missing data never becomes zero and is never extrapolated across: a year in the
            # declared window with an unknown value makes the current state unknown (insufficient)
            problem = "unknown_points_in_window: %s" % (unknown_desc,)
        if problem or len(points) < max(points_min, 2):
            reason = problem or ("insufficient_series: %d numeric point(s) < %d needed for a direction" % (len(points), max(points_min, 2)))
            value = tp.unknown(reason)
            cell = _finish(
                dimension, key, "insufficient", value, chosen["unit"], [chosen], points,
                _merge_coverage([chosen], points), _merge_freshness([chosen]),
                _merge_uncertainty([chosen], "high", reason), counter, _refs([chosen]),
                {"points": [p["numeric"] for p in points], "years": [p["year"] for p in points]},
                excluded=excluded,
            )
            return cell, {"signals": [chosen], "points": points, "pct": None}
        first, last = points[0]["numeric"], points[-1]["numeric"]
        pct_window = sig.relative_change_pct(first, last)
        status, step_pct = sig.status_from_series(points, flat_band)
        prev = points[-2]["numeric"]
        value = {
            "latest": _json_num(last),
            "first": _json_num(first),
            "previous": _json_num(prev),
            "relative_change_pct_window": _json_num(pct_window),
            "relative_change_pct_latest_step": _json_num(step_pct),
            "points": [{"year": p["year"], "value": _json_num(p["numeric"])} for p in points],
        }
        level = None
        if dimension == "stock" and chosen["unit"] == "percent":
            level = stock_level(last, protocol)
        details = {"steps_pct": [], "points_years": [p["year"] for p in points]}
        for i in range(1, len(points)):
            details["steps_pct"].append(_json_num(sig.relative_change_pct(points[i - 1]["numeric"], points[i]["numeric"])))
        if level:
            details["level"] = level
        cell = _finish(
            dimension, key, status, value, chosen["unit"], [chosen], points,
            _merge_coverage([chosen], points), _merge_freshness([chosen]),
            _merge_uncertainty([chosen], _uncertainty_level(chosen, status), "%s latest step %.2f%% vs flat band +-%.1f%%" % (dimension, step_pct if step_pct is not None else 0.0, flat_band)),
            counter, _refs([chosen]), details, level=level, excluded=excluded,
        )
        return cell, {"signals": [chosen], "points": points, "pct": pct_window, "step_pct": step_pct, "status": status}

    # scalar value
    value_raw = chosen.get("value")
    numeric = tp.as_number(value_raw)
    if numeric is None:
        reason = value_raw.get("unknown") if tp.is_unknown(value_raw) else "non_numeric_value"
        cell = _finish(
            dimension, key, "unknown", tp.unknown(reason or "unknown_value"), chosen["unit"], [chosen], None,
            _merge_coverage([chosen]), _merge_freshness([chosen]),
            _merge_uncertainty([chosen], "medium", "value is unknown: %s" % (reason,)),
            counter, _refs([chosen]), {"reason": reason}, excluded=excluded,
        )
        return cell, {"signals": [chosen], "points": [], "pct": None}
    problem = _coverage_problem([chosen], None)
    if problem:
        cell = _finish(
            dimension, key, "insufficient", tp.unknown(problem), chosen["unit"], [chosen], None,
            _merge_coverage([chosen]), _merge_freshness([chosen]),
            _merge_uncertainty([chosen], "high", problem), counter, _refs([chosen]),
            {"reason": problem}, excluded=excluded,
        )
        return cell, {"signals": [chosen], "points": [], "pct": None}
    level = None
    if dimension == "stock" and chosen["unit"] == "percent":
        level = stock_level(numeric, protocol)
    details = {"scalar": True}
    if level:
        details["level"] = level
    cell = _finish(
        dimension, key, "flat", _json_num(numeric), chosen["unit"], [chosen], None,
        _merge_coverage([chosen]), _merge_freshness([chosen]),
        _merge_uncertainty([chosen], "medium", "scalar measurement (level, not a direction)"),
        counter, _refs([chosen]), details, level=level, excluded=excluded,
    )
    return cell, {"signals": [chosen], "points": [], "pct": None, "value": numeric}


def _uncertainty_level(signal, status):
    declared = signal.get("uncertainty", {}).get("level", "medium")
    if status == "unknown":
        return "high"
    return declared


def _refs(signals):
    refs = []
    for s in signals:
        for r in s.get("evidence_refs") or []:
            if r not in refs:
                refs.append(r)
        if s.get("series"):
            for p in s["series"]:
                if p.get("record_id") and p["record_id"] not in refs:
                    refs.append(p["record_id"])
    return refs


def _key_years(key):
    return set(range(key["window_start_year"], key["window_end_year"] + 1))


def build_momentum_cell(all_signals, key, protocol, stock_info, new_info):
    """Momentum derived from stock and new series over the declared window.

    Same direction -> that status; mixed directions -> unknown (sources_conflict) with high
    uncertainty; single source -> that direction with raised uncertainty.
    """
    explicit, excluded = _admissible("momentum", all_signals, key)
    if explicit:
        cell, info = build_series_cell("momentum", all_signals, key, protocol, points_min=1)
        return cell, info

    parts = []
    for label, info in (("stock", stock_info), ("new", new_info)):
        for s in info.get("signals") or []:
            if s.get("series") and not s["freshness"]["stale"]:
                status = info.get("status")
                if status in ("rising", "falling", "flat"):
                    parts.append({"dimension": label, "signal": s, "status": status, "pct": info.get("pct")})
    # de-duplicate by source (a stock signal could carry >1)
    if not parts:
        stale_inputs = []
        for label, info in (("stock", stock_info), ("new", new_info)):
            for s in info.get("signals") or []:
                if s["freshness"]["stale"]:
                    stale_inputs.append(s)
        if stale_inputs:
            reason = "stale: stock/new observations are older than the freshness TTL; no current momentum"
            cell = _empty_cell("momentum", reason, key, excluded, uncertainty_level="high")
            cell["freshness"] = {k: _merge_freshness(stale_inputs)[k] for k in ("collected_at", "age_seconds", "stale", "ttl_seconds")}
            cell["counter_evidence"] = [reason]
            cell["evidence_refs"] = _refs(stale_inputs)
            return cell, {"parts": []}
        cell = _empty_cell("momentum", MISSING_REASONS["momentum"], key, excluded, uncertainty_level="high")
        return cell, {"parts": []}
    directions = {p["status"] for p in parts}
    used_signals = []
    for p in parts:
        if p["signal"] not in used_signals:
            used_signals.append(p["signal"])
    counter = []
    for s in used_signals:
        counter.extend(s.get("counter_evidence") or [])
    freshness = _merge_freshness(used_signals)
    coverage = _merge_coverage(used_signals)
    points = None
    if directions == {"rising"}:
        status, level, reason = "rising", "medium", "stock and new series agree: rising"
    elif directions == {"falling"}:
        status, level, reason = "falling", "medium", "stock and new series agree: falling"
    elif directions == {"flat"}:
        status, level, reason = "flat", "medium", "stock and new series agree: flat"
    elif "rising" in directions and "falling" in directions:
        status, level = "unknown", "high"
        reason = "sources_conflict: stock and new disagree in direction (%s)" % (
            ", ".join("%s=%s" % (p["dimension"], p["status"]) for p in parts),)
        counter.append("source conflict: " + "; ".join(
            "%s(%s) %s" % (p["dimension"], p["signal"]["source"], p["status"]) for p in parts))
    else:
        # mixed flat and rising/falling
        status, level = "unknown", "high"
        reason = "sources_partially_flat: %s" % (", ".join("%s=%s" % (p["dimension"], p["status"]) for p in parts),)
        counter.append("partial agreement only: " + "; ".join(
            "%s(%s) %s" % (p["dimension"], p["signal"]["source"], p["status"]) for p in parts))
    if len({p["dimension"] for p in parts}) == 1:
        level = "high" if status == "unknown" else "medium"
        reason = reason + "; single source only (%s)" % (parts[0]["dimension"],)
    value = {
        "directions": {p["dimension"]: p["status"] for p in parts},
        "relative_change_pct_window": {p["dimension"]: _json_num(p["pct"]) for p in parts},
    }
    cell = {
        "dimension": "momentum",
        "zh": DIMENSION_ZH["momentum"],
        "status": status,
        "value": value if status != "unknown" else tp.unknown(reason),
        "unit": "direction",
        "source": " + ".join(_source_fields(used_signals)[1]),
        "sources": _source_fields(used_signals)[1],
        "source_version": _source_fields(used_signals)[2],
        "window": _merge_window(used_signals),
        "coverage": coverage,
        "freshness": {k: freshness[k] for k in ("collected_at", "age_seconds", "stale", "ttl_seconds")},
        "uncertainty": {"level": level, "reason": reason},
        "counter_evidence": counter,
        "evidence_refs": _refs(used_signals),
        "records": [],
        "excluded_signals": excluded,
    }
    for p in parts:
        cell["records"].extend(_records_for(p["signal"], p["signal"].get("series") and sig.series_points(p["signal"], _key_years(key))[0]))
    return cell, {"parts": parts, "directions": {p["dimension"]: p["status"] for p in parts}}


def _calibrated_fatigue_eval(fresh_signals, key):
    """Evaluate fatigue signals under the calibration guard.

    Returns dict: {mode, value, signals, reason}. mode in:
      calibrated  - fresh + calibrated + generalizable_to_key (numeric values)
      leads       - fresh + uncalibrated + generalizable_to_key
      unknown     - signals present but non-generalizable/non-exhaustive for the key audience
      missing     - no signal
    """
    used, excluded = _admissible("fatigue", fresh_signals, key)
    if not used and not excluded:
        return {"mode": "missing", "signals": [], "reason": MISSING_REASONS["fatigue"]}
    calibrated = [s for s in used if s.get("calibrated") is True and s.get("generalizable_to_key") is True]
    leads_general = [s for s in used if s.get("calibrated") is not True and s.get("generalizable_to_key") is True]
    non_general = [s for s in excluded] + [s for s in used if s.get("generalizable_to_key") is not True]
    if calibrated:
        return {"mode": "calibrated", "signals": calibrated, "non_calibrated": leads_general + non_general}
    if leads_general:
        return {"mode": "leads", "signals": leads_general, "non_general": non_general}
    if used or excluded:
        reasons = []
        for s in used:
            reasons.append("%s: calibrated=%r generalizable_to_key=%r" % (s["id"], s.get("calibrated"), s.get("generalizable_to_key")))
        for x in excluded:
            reasons.append("%s: %s" % (x["signal"], x["reason"]))
        return {"mode": "unknown", "signals": used, "non_general": non_general, "reason": "; ".join(reasons) or "non_generalizable"}
    return {"mode": "missing", "signals": [], "reason": MISSING_REASONS["fatigue"]}


def build_fatigue_cell(all_signals, key, protocol):
    """Fatigue from calibrated, generalizable fatigue signals only; uncalibrated leads stay leads."""
    used_all, excluded = _admissible("fatigue", all_signals, key)
    if not used_all:
        return _empty_cell("fatigue", MISSING_REASONS["fatigue"], key, excluded), {"mode": "missing"}
    fresh = [s for s in used_all if not s["freshness"]["stale"]]
    if not fresh:
        freshness = _merge_freshness(used_all)
        cell = _finish(
            "fatigue", key, "stale", tp.unknown("stale: fatigue observations collected before the freshness TTL"),
            used_all[0]["unit"], used_all, None, _merge_coverage(used_all), freshness,
            _merge_uncertainty(used_all, "high", "stale fatigue observations cannot support a current verdict"),
            ["stale: every fatigue signal is older than its freshness TTL at now"], _refs(used_all),
            {"mode": "stale"}, excluded=excluded,
        )
        return cell, {"mode": "stale"}

    ev = _calibrated_fatigue_eval(fresh, key)
    mode = ev["mode"]
    counter = []
    for s in fresh:
        counter.extend(s.get("counter_evidence") or [])
    if mode == "calibrated":
        sigs = ev["signals"]
        numeric = [tp.as_number(s.get("value")) for s in sigs]
        numeric = [n for n in numeric if n is not None]
        if not numeric:
            reason = "calibrated fatigue signal has unknown value"
            cell = _finish("fatigue", key, "unknown", tp.unknown(reason), sigs[0]["unit"], sigs, None,
                           _merge_coverage(sigs), _merge_freshness(sigs), _merge_uncertainty(sigs, "medium", reason),
                           counter, _refs(sigs), {"mode": mode}, excluded=excluded)
            return cell, {"mode": "unknown", "reason": reason}
        worst = max(numeric)
        level = _level_for_metric("fatigue", worst, protocol)
        calibrated_flag = True
        value = _json_num(worst)
        status = "flat"
        details = {"mode": mode, "calibrated": True, "value": value, "level": level}
        cell = _finish("fatigue", key, status, value, sigs[0]["unit"], sigs, None,
                       _merge_coverage(sigs), _merge_freshness(sigs),
                       _merge_uncertainty(sigs, "low", "calibrated fatigue measurement %.4f (threshold %.2f); calibrated=true" % (worst, protocol["thresholds"].get("fatigue_elevated_from", 0.5))),
                       counter, _refs(sigs), details, level=level, excluded=excluded)
        cell["details"]["calibrated"] = calibrated_flag
        return cell, {"mode": mode, "value": value, "calibrated": True, "level": level,
                      "signals": sigs, "counter": counter}
    if mode == "leads":
        sigs = ev["signals"]
        reason = "uncalibrated leads only (calibrated=false); cannot produce a calibrated fatigue verdict"
        value = {"leads": len(sigs), "calibrated": False, "kind": "线索",
                 "leads_detail": [{"id": s["id"], "metric": s["metric"], "value": s.get("value"), "calibrated": s.get("calibrated")} for s in sigs]}
        details = {"mode": mode, "calibrated": False, "output_kind": "线索"}
        cell = _finish("fatigue", key, "flat" if all(tp.as_number(s.get("value")) is not None for s in sigs) else "unknown",
                       value, sigs[0]["unit"], sigs, None, _merge_coverage(sigs), _merge_freshness(sigs),
                       _merge_uncertainty(sigs, "medium", reason), counter, _refs(sigs), details, excluded=excluded)
        cell["details"]["calibrated"] = False
        return cell, {"mode": mode, "signals": sigs, "counter": counter}
    if mode == "unknown":
        reason = "public fatigue unknown: " + (ev.get("reason") or "non_generalizable signals")
        sigs = ev.get("signals") or []
        counter = list(counter)
        counter.append("fatigue unknown: " + reason)
        if sigs:
            cell = _finish("fatigue", key, "unknown", tp.unknown(reason), sigs[0]["unit"], sigs, None,
                           _merge_coverage(sigs), _merge_freshness(sigs), _merge_uncertainty(sigs, "high", reason),
                           counter, _refs(sigs), {"mode": mode, "calibrated": None}, excluded=excluded)
        else:
            cell = _empty_cell("fatigue", reason, key, excluded, uncertainty_level="high")
            cell["counter_evidence"] = counter
        return cell, {"mode": "unknown", "reason": reason}
    # missing
    cell = _empty_cell("fatigue", MISSING_REASONS["fatigue"], key, excluded)
    return cell, {"mode": "missing"}


def build_scalar_dimension(dimension, all_signals, key, protocol):
    """Recognition / exposure / templating / differentiation: scalar or series evidence."""
    used, excluded = _admissible(dimension, all_signals, key)
    if not used:
        return _empty_cell(dimension, MISSING_REASONS[dimension], key, excluded), {"mode": "missing"}
    fresh_all = [s for s in used if not s["freshness"]["stale"]]
    if not fresh_all:
        freshness = _merge_freshness(used)
        cell = _finish(
            dimension, key, "stale",
            tp.unknown("stale: %s observations collected before the freshness TTL" % (dimension,)),
            used[0]["unit"], used, None, _merge_coverage(used), freshness,
            _merge_uncertainty(used, "high", "stale observations cannot support a current verdict"),
            ["stale: every %s signal is older than its freshness TTL at now" % (dimension,)], _refs(used),
            {"mode": "stale"}, excluded=excluded,
        )
        return cell, {"mode": "stale"}
    # non-generalizable signals never populate a cell (unless calibrated for the key)
    fresh = [s for s in fresh_all if s.get("generalizable_to_key") is not False or s.get("calibrated") is True]
    for s in fresh_all:
        if s not in fresh:
            excluded = list(excluded) + [{"signal": s["id"], "reason": "non_generalizable_to_key"}]
    if not fresh:
        reason = "non_generalizable_to_key: %s signal(s) not generalizable to this audience (%s); " % (
            dimension, ", ".join(s["id"] for s in fresh_all)) + MISSING_REASONS[dimension]
        cell = _empty_cell(dimension, reason, key, excluded, uncertainty_level="high")
        return cell, {"mode": "unknown", "reason": reason}
    has_series = any(s.get("series") for s in fresh)
    if has_series:
        cell, info = build_series_cell(dimension, all_signals, key, protocol, points_min=2)
        return cell, {"mode": "series", "info": info}
    chosen = fresh[0]
    counter = list(chosen.get("counter_evidence") or [])
    stale = [s for s in used if s["freshness"]["stale"]]
    if stale:
        counter.append("stale_signal_ignored: " + ",".join(s["id"] for s in stale))
    raw = chosen.get("value")
    numeric = tp.as_number(raw)
    if numeric is None:
        reason = raw.get("unknown") if tp.is_unknown(raw) else "non_numeric_value"
        cell = _finish(dimension, key, "unknown", tp.unknown(reason or "unknown_value"), chosen["unit"], [chosen],
                       None, _merge_coverage([chosen]), _merge_freshness([chosen]),
                       _merge_uncertainty([chosen], "medium", "value is unknown: %s" % (reason,)),
                       counter, _refs([chosen]), {"mode": "unknown", "reason": reason}, excluded=excluded)
        return cell, {"mode": "unknown", "reason": reason}
    problem = _coverage_problem([chosen], None)
    if problem:
        cell = _finish(dimension, key, "insufficient", tp.unknown(problem), chosen["unit"], [chosen], None,
                       _merge_coverage([chosen]), _merge_freshness([chosen]),
                       _merge_uncertainty([chosen], "high", problem), counter, _refs([chosen]),
                       {"mode": "insufficient", "reason": problem}, excluded=excluded)
        return cell, {"mode": "insufficient", "reason": problem}
    level = _level_for_metric(dimension, numeric, protocol)
    details = {"mode": "scalar", "level": level, "calibrated": chosen.get("calibrated")}
    cell = _finish(dimension, key, "flat", _json_num(numeric), chosen["unit"], [chosen], None,
                   _merge_coverage([chosen]), _merge_freshness([chosen]),
                   _merge_uncertainty([chosen], "low" if chosen.get("calibrated") is True else "medium",
                                      "scalar measurement (level, not a direction)"),
                   counter, _refs([chosen]), details, level=level, excluded=excluded)
    return cell, {"mode": "scalar", "value": numeric, "level": level, "signal": chosen, "counter": counter}


def build_demand_cell(all_signals, key, protocol):
    """Demand is only ever demand evidence: supply/repos/templates never fill it."""
    used, excluded = _admissible("demand", all_signals, key)
    if not used:
        supply_present = sorted(set(s["metric"] for s in all_signals if s["evidence_kind"] == "supply"))
        reason = MISSING_REASONS["demand"]
        cell = _empty_cell("demand", reason, key, excluded)
        if supply_present:
            cell["counter_evidence"].append(
                "supply signals present (%s) but supply is not demand: demand stays unknown" % (", ".join(supply_present),))
        cell["uncertainty"] = {"level": "medium", "reason": reason}
        return cell, {"mode": "missing"}
    cell, info = build_scalar_dimension("demand", all_signals, key, protocol)
    return cell, {"mode": info.get("mode", "scalar")}
