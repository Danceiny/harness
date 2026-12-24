#!/usr/bin/env python3
"""Taste RSI T07 (#147): explainable trend judgment table.

  assess(key, signals, now) -> TrendJudgment (harness.taste.trend/v1)
  trace(judgment)           -> trace chain key -> cell -> source -> record -> raw window
  growth_mmi(...)           -> meaningful_growth | reported_not_trend | unknown

Pure, deterministic, standard library only, Python 3.9 compatible, no network, no wall clock.
Rules and thresholds are frozen in trend_protocol.json (sha256 verified on every load).
"""
from __future__ import annotations

import cells
import signals as sig
import trend_protocol as tp


STAGE_ZH = {
    "unknown": "未知",
    "emerging": "新兴",
    "growing": "技术扩张",
    "mainstream": "主流",
    "saturated": "饱和",
    "declining": "衰退",
    "reviving": "复兴",
}
FATIGUE_ZH = {
    "unknown": "疲劳未知",
    "none_observed": "未观察到疲劳（已校准）",
    "leads_only": "仅有未校准线索",
    "elevated": "疲劳风险升高（已校准）",
}
GROWTH_ZH = {
    "meaningful_growth": "有意义增长",
    "reported_not_trend": "仅报告数值，不称为趋势",
    "unknown": "未知",
}


def _iso(dt):
    return dt.strftime("%Y-%m-%dT%H:%M:%SZ")


def _cell_refs(cell):
    return list(cell.get("evidence_refs") or [])


def _cells_ev(cells_map, names):
    refs = []
    for name in names:
        for r in _cell_refs(cells_map[name]):
            if r not in refs:
                refs.append(r)
    return refs


def _stage_from_cells(cells_map, infos, all_signals, key, protocol):
    """popularity_stage from stock/new/momentum/recognition ONLY.

    Returns {value, detail, rule, label_zh, reason, uncertainty, counter_evidence, evidence_refs}.
    """
    stock, new, momentum, recog = (cells_map["stock"], cells_map["new"], cells_map["momentum"], cells_map["recognition"])
    stock_info = infos["stock"]
    new_info = infos["new"]
    mom_info = infos["momentum"]
    inputs = ["stock", "new", "momentum", "recognition"]
    refs = _cells_ev(cells_map, inputs)
    counter = []
    for name in inputs:
        counter.extend(cells_map[name].get("counter_evidence") or [])

    def out(value, rule, reason, uncertainty="medium", detail=None, extra_counter=None):
        d = {"code": detail or value, "zh": STAGE_ZH.get(value, value)}
        if value == "mainstream" and detail == "classic":
            d["zh"] = "主流（高频经典）"
        if value == "growing":
            d["zh"] = "技术扩张"
            d["code"] = "technical_expansion"
        return {
            "value": value,
            "label_zh": STAGE_ZH.get(value, value),
            "detail": d,
            "rule": rule,
            "inputs": inputs,
            "reason": reason,
            "uncertainty": uncertainty,
            "counter_evidence": counter + list(extra_counter or []),
            "evidence_refs": refs,
        }

    # R-STAGE-UNKNOWN-EMPTY: no usable stock/new/momentum/recognition evidence
    usable_stock = stock["status"] in ("rising", "flat", "falling")
    usable_new = new["status"] in ("rising", "flat", "falling")
    usable_recog = recog["status"] == "flat" and isinstance(recog.get("level"), str)
    if not (usable_stock or usable_new or usable_recog):
        reasons = [cells_map[n]["value"].get("unknown") if tp.is_unknown(cells_map[n]["value"]) else cells_map[n]["status"]
                   for n in ("stock", "new", "momentum", "recognition")]
        return out("unknown", "R-STAGE-UNKNOWN-EMPTY",
                   "no usable stock/new/momentum/recognition evidence: " + "; ".join(str(r) for r in reasons),
                   "high")

    stock_level = (stock_info.get("points") and stock.get("level")) or stock.get("level")
    stock_step = stock_info.get("step_pct")
    stock_dirs = stock_info.get("status")
    new_step = new_info.get("step_pct")
    new_dirs = new_info.get("status")
    flat_band = protocol["thresholds"]["flat_band_pct"]
    recog_high = usable_recog and recog.get("level") == "high"
    trough_step = protocol["thresholds"].get("revival_trough_step_pct", -flat_band)

    # R-STAGE-CONFLICT: stock and new disagree in direction
    if stock_dirs == "rising" and new_dirs == "falling" or stock_dirs == "falling" and new_dirs == "rising":
        counter.append("source conflict: stock(%s) %s vs new(%s) %s" % (
            stock.get("source"), stock_dirs, new.get("source"), new_dirs))
        return out("unknown", "R-STAGE-CONFLICT",
                   "stock and new series disagree in direction (stock=%s, new=%s); sources_conflict_in_momentum" % (stock_dirs, new_dirs),
                   "high", detail="sources_conflict", extra_counter=counter[-1:])

    # R-STAGE-REVIVING: trough then rising from below the earlier peak, with nostalgia or rising new supply
    points = stock_info.get("points") or []
    if points:
        steps = []
        for i in range(1, len(points)):
            steps.append(sig.relative_change_pct(points[i - 1]["numeric"], points[i]["numeric"]))
        latest_step = steps[-1] if steps else None
        had_trough = any(s is not None and s <= trough_step for s in steps[:-1])
        peak = max(p["numeric"] for p in points[:-1])
        below_peak = points[-1]["numeric"] < peak
        nostalgia = [
            s for s in all_signals
            if s["dimension"] == "context" and not s["freshness"]["stale"]
            and (s.get("detail") or {}).get("nostalgia") is True
        ]
        new_rising = new_dirs == "rising"
        if latest_step is not None and latest_step >= flat_band and had_trough and below_peak and (nostalgia or new_rising):
            why = "nostalgia context signals" if nostalgia else "rising new supply"
            if nostalgia:
                for s in nostalgia:
                    for r in s.get("evidence_refs") or []:
                        if r not in refs:
                            refs.append(r)
            return out("reviving", "R-STAGE-REVIVING",
                       "stock had a trough (step <= %.1f%%) and the latest step is %+.2f%% from below its earlier peak, supported by %s" % (
                           trough_step, latest_step, why),
                       "medium", detail="revival")

    # R-STAGE-DECLINING: latest stock step <= -10%
    if stock_dirs == "falling":
        return out("declining", "R-STAGE-DECLINING",
                   "latest stock step %.2f%% <= -%.1f%%" % (stock_step, flat_band), "medium")

    stock_high = stock_level in ("high", "ubiquitous")
    stock_ubiquitous = stock_level == "ubiquitous"
    stock_flat = stock_dirs == "flat"

    # R-STAGE-SATURATED: stock high, latest step flat, and new falling
    if stock_high and stock_flat and new_dirs == "falling":
        return out("saturated", "R-STAGE-SATURATED",
                   "stock level is %s (%.2f%%), latest step is flat (%+.2f%%), and new supply is falling (%+.2f%%)" % (
                       stock_level, points[-1]["numeric"] if points else stock["value"] if isinstance(stock["value"], (int, float)) else 0.0,
                       stock_step if stock_step is not None else 0.0, new_step if new_step is not None else 0.0),
                   "medium", detail="saturation")

    # R-STAGE-MAINSTREAM-CLASSIC: high stock, flat step, high recognition (old/stable is not declining)
    if stock_high and stock_flat and recog_high:
        return out("mainstream", "R-STAGE-MAINSTREAM-CLASSIC",
                   "stock level is %s with flat latest step (%+.2f%%) and high recognition (%.2f): established/classic mainstream, not declining just because it is old" % (
                       stock_level, stock_step if stock_step is not None else 0.0, recog["value"] if isinstance(recog["value"], (int, float)) else 0.0),
                   "low" if stock_level == "high" else "medium", detail="classic")

    # R-STAGE-MAINSTREAM: stock high/ubiquitous and (recognition high or flat step or ubiquitous)
    if stock_high and (recog_high or stock_flat or stock_ubiquitous):
        why = []
        if stock_ubiquitous:
            why.append("stock level ubiquitous (>= %s%%)" % protocol["thresholds"]["stock_level_percent"].get("ubiquitous_from", 50.0))
        if stock_flat:
            why.append("latest stock step flat (%+.2f%%)" % (stock_step if stock_step is not None else 0.0))
        if recog_high:
            why.append("high recognition")
        return out("mainstream", "R-STAGE-MAINSTREAM",
                   "stock level is %s and " % stock_level + ", ".join(why), "medium", detail="established")

    # R-STAGE-GROWING: momentum rising and (stock high or stock+new both rising)
    mom_dirs = mom_info.get("directions") or {}
    mom_rising = any(v == "rising" for v in mom_dirs.values()) and all(v == "rising" for v in mom_dirs.values()) if mom_dirs else False
    if mom_rising and (stock_high or (stock_dirs == "rising" and new_dirs == "rising")):
        why = []
        if stock_dirs == "rising":
            why.append("stock rising %+.2f%% (%.2f%% level %s)" % (stock_step, points[-1]["numeric"] if points else 0.0, stock_level))
        if new_dirs == "rising":
            why.append("new rising %+.2f%%" % (new_step,))
        if stock_dirs != "rising" and new_dirs != "rising":
            why.append("explicit momentum rising")
        return out("growing", "R-STAGE-GROWING",
                   "technical expansion (supply/usage only, not public preference): " + "; ".join(why),
                   "low" if stock_dirs == "rising" and new_dirs == "rising" else "medium", detail="technical_expansion")

    # R-STAGE-EMERGING: stock low/medium and rising (not revival, not growing)
    if stock_dirs == "rising" and stock_level in ("low", "medium"):
        return out("emerging", "R-STAGE-EMERGING",
                   "stock level is %s (%.2f%%) and rising %+.2f%%, not yet high" % (
                       stock_level, points[-1]["numeric"] if points else 0.0, stock_step),
                   "medium", detail="emerging")

    return out("unknown", "R-STAGE-UNKNOWN",
               "stock=%s (level=%s, step=%s), new=%s, momentum=%s, recognition=%s: no stage rule settles" % (
                   stock_dirs, stock_level, ("%.2f%%" % stock_step) if stock_step is not None else "n/a",
                   new_dirs, mom_dirs or "n/a", recog["status"]),
               "high")


def _fatigue_from_cells(cells_map, fatigue_info):
    """fatigue_risk from fatigue/templating/differentiation signals only.

    - calibrated, generalizable, fresh fatigue >= 0.5 -> elevated
    - calibrated, generalizable, fresh fatigue < 0.5  -> none_observed
    - uncalibrated fresh generalizable leads          -> leads_only
    - non-generalizable/non-exhaustive leads          -> unknown ("public fatigue unknown")
    - no fatigue signal                               -> unknown
    templating/differentiation are never enough, alone, for a fatigue verdict.
    """
    fatigue = cells_map["fatigue"]
    inputs = ["fatigue", "templating", "differentiation"]
    refs = []
    for name in inputs:
        for r in _cell_refs(cells_map[name]):
            if r not in refs:
                refs.append(r)
    counter = []
    for name in inputs:
        counter.extend(cells_map[name].get("counter_evidence") or [])
    mode = fatigue_info.get("mode", "missing")
    threshold = cells_map.get("_fatigue_elevated_from", 0.5)
    value, rule, reason, level = "unknown", "R-FATIGUE-UNKNOWN-MISSING", cells.MISSING_REASONS["fatigue"], "medium"
    if mode == "calibrated":
        v = fatigue_info.get("value")
        if v is not None and v >= threshold:
            value, rule = "elevated", "R-FATIGUE-ELEVATED"
            reason = "calibrated, generalizable fatigue measurement %.4f >= %.2f" % (v, threshold)
            level = "low"
        else:
            value, rule = "none_observed", "R-FATIGUE-NONE-OBSERVED"
            reason = "calibrated, generalizable fatigue measurement %.4f < %.2f" % (v if v is not None else -1, threshold)
            level = "low"
    elif mode == "leads":
        value, rule = "leads_only", "R-FATIGUE-LEADS-ONLY"
        reason = "uncalibrated fatigue leads (calibrated=false): leads only, never a calibrated fatigue verdict"
        level = "medium"
    elif mode == "unknown":
        value, rule = "unknown", "R-FATIGUE-UNKNOWN-NON-GENERALIZABLE"
        reason = fatigue_info.get("reason") or "non-generalizable fatigue signals"
        level = "high"
    elif mode == "stale":
        value, rule = "unknown", "R-FATIGUE-UNKNOWN-STALE"
        reason = "fatigue observations are stale (older than the freshness TTL): no current fatigue verdict"
        level = "high"
    else:
        # missing
        tmpl = cells_map["templating"]
        diff = cells_map["differentiation"]
        if tmpl["status"] != "unknown" or diff["status"] != "unknown":
            reason = reason + "; templating/differentiation alone never produce a fatigue verdict"
    if value == "unknown" and ("public" in reason.lower() or "generalizable" in reason.lower() or "non_generalizable" in reason.lower()):
        label_zh = "公众疲劳未知"
    else:
        label_zh = FATIGUE_ZH.get(value, value)
    return {
        "value": value,
        "label_zh": label_zh,
        "rule": rule,
        "inputs": inputs,
        "reason": reason,
        "uncertainty": level,
        "counter_evidence": counter,
        "evidence_refs": refs,
        "calibrated_verdict": value in ("elevated", "none_observed"),
    }


def _metric_series(all_signals, metric, years):
    """The signal with `metric` whose series covers the window; None when absent."""
    candidates = [s for s in all_signals if s["metric"] == metric]
    if not candidates:
        return None
    series_candidates = [s for s in candidates if s.get("series")]
    return (series_candidates or candidates)[0]


def _source_summary(signal, years, flat_band):
    """Direction/percent summary of one source over the declared key window."""
    out = {
        "metric": signal["metric"],
        "source": signal["source"],
        "source_version": signal["source_version"],
        "unit": signal["unit"],
        "fresh": not signal["freshness"]["stale"],
        "freshness": signal["freshness"],
        "window": signal["window"],
        "evidence_refs": list(signal.get("evidence_refs") or []),
        "record_ids": [r.get("record_id") for r in cells._records_for(signal, signal.get("series") and sig.series_points(signal, years)[0])],
    }
    if signal.get("series"):
        points, unknown_pts = sig.series_points(signal, years)
        if unknown_pts:
            out["value"] = tp.unknown("unknown_points_in_window")
            out["status"] = "unknown"
            return out
        if len(points) < 2:
            out["value"] = tp.unknown("fewer_than_two_points_in_window")
            out["status"] = "unknown"
            return out
        pct = sig.relative_change_pct(points[0]["numeric"], points[-1]["numeric"])
        direction = sig.direction_of(pct, flat_band)
        steps = []
        for i in range(1, len(points)):
            steps.append(cells._json_num(sig.relative_change_pct(points[i - 1]["numeric"], points[i]["numeric"])))
        out["value"] = {
            "first": cells._json_num(points[0]["numeric"]),
            "last": cells._json_num(points[-1]["numeric"]),
            "points": [{"year": p["year"], "value": cells._json_num(p["numeric"])} for p in points],
        }
        out["relative_change_pct"] = cells._json_num(pct)
        out["steps_pct"] = steps
        out["latest_step_pct"] = steps[-1] if steps else None
        out["direction"] = direction
        out["status"] = direction
        return out
    num = tp.as_number(signal.get("value"))
    out["value"] = tp.unknown("no_series_to_measure_change") if num is None else cells._json_num(num)
    out["status"] = "unknown"
    out["direction"] = None
    return out


def growth_mmi(all_signals, key, protocol, cells_map=None):
    """growth_call under the T01 protocol MMI secondary_trend rule.

    meaningful_growth only when both protocol sources (css_share_november_median and
    github_new_repo_count_jul_nov) are fresh and numeric, move in the same direction, and each
    changes >= 10.0% relative over the declared key window. Single-source change, <10%, or
    conflicting directions -> reported_not_trend. Missing/stale/unknown -> unknown.
    """
    mmi = protocol["growth_mmi"]
    flat_band = mmi["min_relative_change_pct"]
    years = set(range(key["window_start_year"], key["window_end_year"] + 1))
    pair = list(mmi["metric_pair"])
    summaries = {}
    for metric in pair:
        signal = _metric_series(all_signals, metric, years)
        summaries[metric] = _source_summary(signal, years, flat_band) if signal else None
    present = {m: s for m, s in summaries.items() if s is not None}
    usable = {m: s for m, s in present.items() if s.get("fresh") and s.get("direction") in ("rising", "flat", "falling")}
    refs = []
    for s in present.values():
        for r in s.get("evidence_refs") or []:
            if r not in refs:
                refs.append(r)
    counter = []
    out = {
        "metric_pair": pair,
        "min_relative_change_pct": flat_band,
        "require_both_sources": True,
        "require_same_direction": True,
        "window": {"years": sorted(years)},
        "sources": summaries,
        "evidence_refs": refs,
    }

    def finish(value, rule, reason, level="medium", extra_counter=None):
        out.update({
            "value": value,
            "label_zh": GROWTH_ZH.get(value, value),
            "rule": rule,
            "reason": reason,
            "uncertainty": {"level": level, "reason": reason},
            "counter_evidence": counter + list(extra_counter or []),
        })
        return out

    # record stale/unknown sources as counter-evidence
    for m, s in present.items():
        if not s.get("fresh"):
            counter.append("stale source: %s collected_at %s is older than its freshness TTL" % (
                m, s["freshness"]["collected_at"]))
        elif s.get("direction") == "unknown":
            counter.append("unknown source: %s has no usable change (%s)" % (m, s.get("value")))

    if not usable:
        reason = "neither protocol source is fresh and numeric in window %s" % (key["window"],)
        return finish("unknown", "R-MMI-MISSING", reason, "high")

    if len(usable) < len(pair):
        have = sorted(usable.keys())
        missing = sorted(set(pair) - set(usable.keys()))
        reasons = []
        for m in missing:
            if summaries.get(m) is None:
                reasons.append("%s: missing" % m)
            elif not summaries[m].get("fresh"):
                reasons.append("%s: stale" % m)
            else:
                reasons.append("%s: unknown" % m)
        # a single-source change is reported as numbers, never as a meaningful trend
        val = ", ".join("%s %+.2f%%" % (m, usable[m]["relative_change_pct"]) for m in have if usable[m].get("relative_change_pct") is not None)
        return finish("reported_not_trend", "R-MMI-SINGLE-SOURCE",
                      "single source only (%s; %s): %s; needs both protocol sources same-direction and each >= %.1f%%" % (
                          ", ".join(have), "; ".join(reasons), val or "no numeric change", flat_band),
                      "high", extra_counter=["missing_source: " + "; ".join(reasons)])

    dirs = {m: usable[m]["direction"] for m in pair}
    pcts = {m: usable[m].get("relative_change_pct") for m in pair}
    rising_ok = all(dirs[m] == "rising" and pcts[m] is not None and pcts[m] >= flat_band for m in pair)
    falling_ok = all(dirs[m] == "falling" and pcts[m] is not None and pcts[m] <= -flat_band for m in pair)
    if rising_ok:
        return finish("meaningful_growth", "R-MMI-DUAL-SOURCE",
                      "both sources rising over %s and each >= %.1f%%: %s" % (
                          key["window"], flat_band,
                          ", ".join("%s %+.2f%%" % (m, pcts[m]) for m in pair)),
                      "low")
    if falling_ok:
        return finish("reported_not_trend", "R-MMI-FALLING-BOTH",
                      "both sources falling (%s): a meaningful decline, not growth" % (
                          ", ".join("%s %+.2f%%" % (m, pcts[m]) for m in pair),), "medium")
    detail = "; ".join("%s(%s) %s %+.2f%%" % (m, usable[m]["source"], dirs[m], pcts[m] if pcts[m] is not None else 0.0) for m in pair)
    opposite = {dirs[m] for m in pair} == {"rising", "falling"}
    if opposite:
        # source conflict: one source rises while the other falls; name the disagreeing sources
        counter.append("source conflict: " + detail)
        return finish("reported_not_trend", "R-MMI-DISAGREE",
                      "sources disagree in direction: " + detail, "high",
                      extra_counter=["disagreeing source: " + detail])
    below = [m for m in pair if dirs[m] == "flat" or pcts[m] is None or (dirs[m] == "rising" and pcts[m] < flat_band) or (dirs[m] == "falling" and pcts[m] > -flat_band)]
    return finish("reported_not_trend", "R-MMI-DISAGREE",
                  "directions %s but not every source reaches >= %.1f%%: %s" % (
                      "/".join("%s=%s" % (m, dirs[m]) for m in pair), flat_band, detail),
                  "medium", extra_counter=["below_threshold: " + ",".join(below), "disagreeing source: " + detail])


def assess(key, signals, now, protocol=None, include_trace=False):
    """Assess a trend key from named, sourced signals at instant `now`.

    Returns a structured TrendJudgment (harness.taste.trend/v1). Pure and deterministic:
    no wall clock, no network, no model calls. Raises TrendError with a named code for
    lookahead (lookahead_refused), invalid key/signal, disallowed evidence_kind, etc.
    """
    norm_key = sig.validate_key(key)
    now_dt = tp.parse_instant(now, where="now")
    if protocol is None:
        protocol = tp.load_protocol()
    else:
        # a supplied protocol is still checked for integrity
        if protocol.get("trend_protocol_sha256") not in (None, tp.protocol_sha256()):
            raise tp.TrendError("protocol_hash_mismatch", "supplied protocol hash does not match its content")

    normalized = sig.normalize_signals(signals, protocol, now_dt)
    years = sig.key_years(norm_key)
    cells_map = {}
    infos = {}

    cells_map["stock"], infos["stock"] = cells.build_series_cell("stock", normalized, norm_key, protocol)
    cells_map["new"], infos["new"] = cells.build_series_cell("new", normalized, norm_key, protocol, points_min=1)
    cells_map["momentum"], infos["momentum"] = cells.build_momentum_cell(normalized, norm_key, protocol,
                                                                          infos["stock"], infos["new"])
    cells_map["demand"], _ = cells.build_demand_cell(normalized, norm_key, protocol)
    cells_map["recognition"], infos["recognition"] = cells.build_scalar_dimension("recognition", normalized, norm_key, protocol)
    cells_map["exposure"], infos["exposure"] = cells.build_scalar_dimension("exposure", normalized, norm_key, protocol)
    cells_map["fatigue"], infos["fatigue"] = cells.build_fatigue_cell(normalized, norm_key, protocol)
    cells_map["templating"], infos["templating"] = cells.build_scalar_dimension("templating", normalized, norm_key, protocol)
    cells_map["differentiation"], infos["differentiation"] = cells.build_scalar_dimension("differentiation", normalized, norm_key, protocol)

    cells_map["_fatigue_elevated_from"] = protocol["thresholds"].get("fatigue_elevated_from", 0.5)
    popularity_stage = _stage_from_cells(cells_map, infos, normalized, norm_key, protocol)
    fatigue_risk = _fatigue_from_cells(cells_map, infos["fatigue"])
    cells_map.pop("_fatigue_elevated_from", None)
    growth_call = growth_mmi(normalized, norm_key, protocol, cells_map)

    context = [
        {"id": s["id"], "metric": s["metric"], "value": s.get("value"), "unit": s["unit"],
         "source": s["source"], "source_version": s["source_version"], "window": s["window"],
         "freshness": s["freshness"], "evidence_refs": s["evidence_refs"], "detail": s["detail"]}
        for s in normalized if s["dimension"] == "context"
    ]
    used_ids = sorted({s["id"] for s in normalized if s["dimension"] in tp.DIMENSIONS or s["dimension"] == "context"})
    judgment = {
        "schema": tp.JUDGMENT_SCHEMA,
        "key": {
            "style": norm_key["style"],
            "audience": norm_key["audience"],
            "region": norm_key["region"],
            "window": norm_key["window"],
            "window_start_year": norm_key["window_start_year"],
            "window_end_year": norm_key["window_end_year"],
        },
        "assessed_at": _iso(now_dt),
        "protocol": {
            "id": protocol.get("id"),
            "trend_protocol_sha256": protocol.get("trend_protocol_sha256"),
            "parent_protocol_sha256": protocol.get("parent_protocol_sha256"),
        },
        "dimensions": {d: cells_map[d] for d in tp.DIMENSIONS},
        "popularity_stage": popularity_stage,
        "fatigue_risk": fatigue_risk,
        "growth_call": growth_call,
        "context_signals": context,
        "signals_used": used_ids,
        "signal_count": len(normalized),
        "unknown_state": protocol.get("unknown_state", {}),
        "limits": list(protocol.get("limits") or []),
    }
    judgment["judgment_digest"] = tp.canonical_digest({
        "key": judgment["key"],
        "assessed_at": judgment["assessed_at"],
        "dimensions": {d: {k: judgment["dimensions"][d][k] for k in (
            "status", "value", "unit", "source", "source_version", "window", "coverage", "freshness",
            "uncertainty", "counter_evidence", "evidence_refs")} for d in tp.DIMENSIONS},
        "popularity_stage": popularity_stage,
        "fatigue_risk": fatigue_risk,
        "growth_call": growth_call,
    })
    if include_trace:
        judgment["trace"] = trace(judgment)
    return judgment


def trace(judgment):
    """Return the evidence chain for every dimension cell:

      key -> cell -> source -> record -> raw window

    For each of the nine dimensions: {dimension, status, value, source, source_version,
    window, records: [{record_id, snapshot_path, record_path, raw_window, collected_at,
    source, source_version, value}], evidence_refs, uncertain}. Unknown cells keep their
    reason and an empty record list; nothing is invented.
    """
    key = judgment["key"]
    chain = {
        "schema": tp.TRACE_SCHEMA,
        "key": key,
        "assessed_at": judgment["assessed_at"],
        "judgment_digest": judgment.get("judgment_digest"),
        "cells": [],
    }
    for dim in tp.DIMENSIONS:
        cell = judgment["dimensions"][dim]
        records = []
        for r in cell.get("records") or []:
            records.append({
                "record_id": r.get("record_id"),
                "snapshot_path": r.get("snapshot_path"),
                "record_path": r.get("record_path"),
                "raw_window": r.get("raw_window"),
                "collected_at": r.get("collected_at"),
                "source": r.get("source"),
                "source_version": r.get("source_version"),
                "value": r.get("value"),
            })
        chain["cells"].append({
            "dimension": dim,
            "zh": cell.get("zh"),
            "status": cell.get("status"),
            "value": cell.get("value"),
            "source": cell.get("source"),
            "source_version": cell.get("source_version"),
            "window": cell.get("window"),
            "freshness": cell.get("freshness"),
            "uncertainty": cell.get("uncertainty"),
            "evidence_refs": cell.get("evidence_refs"),
            "records": records,
            "unknown": tp.is_unknown(cell.get("value")),
        })
    chain["stage"] = {
        "value": judgment["popularity_stage"]["value"],
        "rule": judgment["popularity_stage"]["rule"],
        "inputs": judgment["popularity_stage"]["inputs"],
        "evidence_refs": judgment["popularity_stage"]["evidence_refs"],
    }
    chain["fatigue_risk"] = {
        "value": judgment["fatigue_risk"]["value"],
        "rule": judgment["fatigue_risk"]["rule"],
        "inputs": judgment["fatigue_risk"]["inputs"],
        "evidence_refs": judgment["fatigue_risk"]["evidence_refs"],
    }
    chain["growth_call"] = {
        "value": judgment["growth_call"]["value"],
        "rule": judgment["growth_call"]["rule"],
        "metric_pair": judgment["growth_call"]["metric_pair"],
        "evidence_refs": judgment["growth_call"]["evidence_refs"],
        "sources": {
            m: {"source": s["source"], "source_version": s["source_version"], "window": s["window"],
                "relative_change_pct": s.get("relative_change_pct"), "record_ids": s.get("record_ids"),
                "evidence_refs": s.get("evidence_refs"), "fresh": s.get("fresh")}
            for m, s in judgment["growth_call"]["sources"].items() if s is not None
        },
    }
    return chain
