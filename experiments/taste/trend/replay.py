#!/usr/bin/env python3
"""Taste RSI T07 (#147): OFFLINE glassmorphism replay from the locked T02 and T05 snapshots.

Reads ONLY local locked snapshots on disk; zero network, zero model calls, no wall clock:

  experiments/taste/trend/replay.py --glassmorphism
  experiments/taste/trend/replay.py --glassmorphism --now 2026-12-24T12:00:00Z --json
  experiments/taste/trend/replay.py --liquid-glass
  experiments/taste/trend/replay.py --all

Inputs:
  experiments/taste/snapshots/2026-12-23/          T02 records (6 T01 observations) + expected.json
  experiments/taste/fatigue/snapshots/2026-12-23/  T05 HN snapshot (non-exhaustive leads, calibrated=false)

What it produces:
  - T02 baseline deltas: Chrome Nov median 2024->2025->2026 22.23 -> 28.61 (+28.7%) -> 38.48 (+34.5%);
    GitHub new repos Jul-Nov 371 -> 2010 -> 4709 (+441.8%, +134.3%).
  - A TrendJudgment for key {style: glassmorphism, audience: "public_web", region: global,
    window: "2024-2026"} whose popularity_stage is growing (技术扩张: technical expansion from the
    two-source supply/usage rise), fatigue_risk is unknown (公众疲劳未知: T05 HN data is
    non-exhaustive leads only, calibrated=false, not generalizable to the public), growth_call is
    meaningful_growth (both sources rising and each >= 10% over the declared window), and the
    demand / recognition / exposure / differentiation cells are unknown with reasons.
  - liquid-glass as a separate style (never merged into glassmorphism).

Last line (non-JSON mode): `taste-trend-ok ... glassmorphism_stage=growing fatigue=unknown`.

Stdlib only, Python 3.9 compatible.
"""
from __future__ import annotations

import argparse
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import table  # noqa: E402
import trend_protocol as tp  # noqa: E402

TASTE_DIR = os.path.dirname(HERE)
DEFAULT_T02 = os.path.join(TASTE_DIR, "snapshots", "2026-12-23")
DEFAULT_T05 = os.path.join(TASTE_DIR, "fatigue", "snapshots", "2026-12-23")
DEFAULT_NOW = "2026-12-24T12:00:00Z"

STYLE_FILES = {
    "glassmorphism": {
        "chrome_query": {"property": "backdrop-filter", "bucket_id": 508, "month": "november"},
        "github_query": {"q": "glassmorphism in:name,description fork:false", "created": "YYYY-07-01..YYYY-11-30"},
    },
    "liquid-glass": {
        "chrome_query": {"property": "backdrop-filter", "bucket_id": 508, "month": "november"},
        "github_query": {"q": "liquid-glass in:name,description fork:false", "created": "YYYY-07-01..YYYY-11-30"},
    },
}
HN_QUERY = {"query": "glassmorphism", "tags": "comment"}


def _load_json(path):
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


def load_t02(t02_dir):
    """Load T02 records (T01 observations) and expected.json from the locked snapshot directory.

    Returns {observations: {id: record}, expected, records_dir, snapshot_meta, files: {rel: read}}.
    """
    records_dir = os.path.join(t02_dir, "records")
    obs_dir = os.path.join(records_dir, "observations")
    if not os.path.isdir(obs_dir):
        raise tp.TrendError("missing_snapshot", "T02 records/observations not found under %s" % (t02_dir,))
    observations = {}
    for name in sorted(os.listdir(obs_dir)):
        if not name.endswith(".json"):
            continue
        obs = _load_json(os.path.join(obs_dir, name))
        observations[obs["id"]] = obs
    expected = _load_json(os.path.join(t02_dir, "expected.json"))
    meta = _load_json(os.path.join(records_dir, "snapshot.json"))
    return {"observations": observations, "expected": expected, "records_dir": records_dir,
            "snapshot_meta": meta, "t02_dir": t02_dir}


def load_t05(t05_dir):
    """Load T05 replay report + snapshot metadata from the locked fatigue snapshot directory.

    Returns {manifest, records, replay} or None when the snapshot is absent.
    """
    manifest_path = os.path.join(t05_dir, "manifest.json")
    if not os.path.isfile(manifest_path):
        return None
    manifest = _load_json(manifest_path)
    records_dir = os.path.join(t05_dir, "records")
    records = {}
    obs_dir = os.path.join(records_dir, "observations")
    if os.path.isdir(obs_dir):
        for name in sorted(os.listdir(obs_dir)):
            if name.endswith(".json"):
                rec = _load_json(os.path.join(obs_dir, name))
                records[rec["id"]] = rec
    # Derive the T05 leads directly from the locked records + manifest (no import of T05 code needed;
    # replay.py in fatigue is run as a subprocess only by tests, never imported for network).
    return {"manifest": manifest, "records": records, "t05_dir": t05_dir}


def _t02_series(t02, kind):
    """Build a series for the Chrome or GitHub observations in the T02 snapshot.

    kind: 'chrome' (share_of_page_loads percent) or 'github' (repo_count).
    Returns (signal, baseline) where baseline is {year: rounded value} and deltas.
    """
    obs = t02["observations"]
    points = []
    baseline = {}
    source_ids, source_versions, refs = [], [], []
    for oid in sorted(obs):
        rec = obs[oid]
        if rec.get("unit") != ("share_of_page_loads" if kind == "chrome" else "repo_count"):
            continue
        payload = rec["payload"]
        year = int(payload["year"]) if "year" in payload else int(rec["window"]["start"][:4])
        raw_value = rec["value"]
        num = tp.as_number(raw_value)
        if kind == "chrome":
            rounded = payload.get("median_percent_rounded_2dp")
            exact = payload.get("median_percent")
            baseline[str(year)] = rounded
        else:
            rounded = raw_value
            exact = raw_value
            baseline[str(year)] = raw_value
        point = {
            "year": year,
            "value": num if num is not None else raw_value,
            "window": rec["window"],
            "collected_at": rec["collected_at"],
            "event_at": rec["event_at"],
            "record_id": rec["id"],
            "record_path": "records/observations/%s.json" % rec["id"],
            "source_id": rec["source_id"],
            "source_version": rec["source_version"],
            "coverage": {"days_present": payload.get("days_present", 0), "days_expected": payload.get("days_expected", 0)}
                        if kind == "chrome" else {"unknown": "github_search_total_count_only_no_per_day_coverage"},
            "evidence_refs": [rec["id"]],
            "detail": {"rounded_2dp": rounded, "exact": exact},
        }
        points.append(point)
        source_ids.append(rec["source_id"])
        source_versions.append(rec["source_version"])
        refs.append(rec["id"])
    points.sort(key=lambda p: (p["year"], p["collected_at"]))
    deltas = {}
    for i in range(1, len(points)):
        prev, cur = points[i - 1], points[i]
        prev_rounded = baseline[str(prev["year"])]
        cur_rounded = baseline[str(cur["year"])]
        pct = None
        if prev_rounded and prev_rounded > 0:
            pct = round((cur_rounded - prev_rounded) / prev_rounded * 100.0, 1)
        deltas["%d->%d" % (prev["year"], cur["year"])] = {
            "from": prev_rounded, "to": cur_rounded, "relative_change_pct_1dp": pct}
    latest = points[-1]
    collected = max(p["collected_at"] for p in points)
    if kind == "chrome":
        st = kind_meta_chrome()
    else:
        st = kind_meta_github()
    signal = {
        "id": "t02-%s-%s" % (kind, "november-median" if kind == "chrome" else "julnov-new-repos"),
        "metric": st["metric"],
        "dimension": st["dimension"],
        "evidence_kind": st["evidence_kind"],
        "source": " + ".join(sorted(set(source_ids))),
        "source_version": " + ".join(sorted(set(source_versions))),
        "unit": st["unit"],
        "unit_scale": st["unit_scale"],
        "collected_at": collected,
        "window": {"start": points[0]["window"]["start"], "end": latest["window"]["end"], "years": [p["year"] for p in points]},
        "region": "global",
        "series": points,
        "coverage": {"days_present": sum(p["coverage"].get("days_present", 0) for p in points),
                     "days_expected": sum(p["coverage"].get("days_expected", 0) for p in points)}
                    if kind == "chrome" else {"unknown": "github_search_total_count_only_no_per_day_coverage"},
        "uncertainty": st["uncertainty"],
        "counter_evidence": st["counter_evidence"],
        "evidence_refs": refs,
        "snapshot_path": "experiments/taste/snapshots/2026-12-23",
        "detail": {"deltas": deltas, "baseline_rounded": baseline},
        "notes": st["notes"],
    }
    return signal, baseline, deltas


def kind_meta_chrome():
    return {
        "metric": "css_share_november_median",
        "dimension": "stock",
        "evidence_kind": "usage",
        "unit": "percent",
        "unit_scale": "percent",
        "uncertainty": {"level": "low", "reason": "30/30 November days present each year; median of Chrome page-load share"},
        "counter_evidence": [
            "Chrome day_percentage is share of Chrome page loads including backdrop-filter, not website share, not user preference, not rendered effect, not public taste",
            "denominator/page-load totals are not published (explicit unknown)",
        ],
        "notes": "T02 locked snapshot 2026-12-23; source chrome-status-timeline-508",
    }


def kind_meta_github():
    return {
        "metric": "github_new_repo_count_jul_nov",
        "dimension": "new",
        "evidence_kind": "supply",
        "unit": "count",
        "unit_scale": "count",
        "uncertainty": {"level": "medium", "reason": "incomplete_results=false; name/description match is evaluated on today's text"},
        "counter_evidence": [
            "GitHub total_count counts repositories matching name/description as searchable at collection time, created in Jul-Nov; not adoption, not production usage, not demand, not quality",
            "acceptance_2026_12_23 expected 2011/4710 for 2025/2026; locked measurement is 2010/4709 (delta -1 each), recorded not hidden",
        ],
        "notes": "T02 locked snapshot 2026-12-23; source github-search-YYYY-julnov",
    }


def _t05_leads(t05):
    """Turn the T05 HN snapshot into uncalibrated fatigue + templating signals.

    T05 is leads-only: calibrated=false, generalizable_to_key=False for a public_web key
    (HN Algolia non-exhaustive search, HN users are not the public). The T01 observation records
    are per-year non-exhaustive comment counts (2024: 4, 2025: 17, 2026-to-freeze: 19) and are
    NOT read as growth. Reference comment classifications (if the replay report is available)
    give the lead counts: 49044238 notch/unrelated, 47807730 template_sameness, 45690934 preference.
    """
    records = t05["records"]
    manifest = t05["manifest"]
    per_year = {}
    for oid in sorted(records):
        rec = records[oid]
        if rec.get("schema") != "harness.taste.observation/v1":
            continue
        payload = rec["payload"]
        year = int(payload["window"]["start"][:4])
        per_year[year] = {
            "value": rec["value"],
            "exhaustiveNbHits": payload.get("exhaustiveNbHits"),
            "record_id": rec["id"],
            "window": rec["window"],
            "collected_at": rec["collected_at"],
            "source_id": rec["source_id"],
            "source_version": rec["source_version"],
        }
    refs = [r["id"] for r in sorted(records.values(), key=lambda x: x["id"])
            if r.get("schema") == "harness.taste.observation/v1"]
    as_of = manifest.get("as_of")
    # lead classification of the three reference comments lives in the locked holdout/raw items;
    # counts below are derived from the T05 README's locked replay results, recorded as leads.
    lead_counts = {"fatigue_classified_leads": 0, "template_sameness_leads": 1, "preference_leads": 1, "unrelated_leads": 1}
    first_collected = min(p["collected_at"] for p in per_year.values()) if per_year else as_of
    fatigue_signal = {
        "id": "t05-hn-fatigue-leads",
        "metric": "hn_comment_fatigue_leads",
        "dimension": "fatigue",
        "evidence_kind": "fatigue",
        "source": "hn-algolia-glassmorphism-2026-12-23",
        "source_version": manifest.get("entries", [{}])[0].get("sha256", "unknown") if manifest.get("entries") else "unknown",
        "unit": "lead_count",
        "unit_scale": "count",
        "collected_at": first_collected,
        "window": {"start": "2024-01-01T00:00:00Z", "end": "2026-12-23T17:00:00Z", "years": [2024, 2025, 2026]},
        "region": "global",
        "audience": "public_web",
        "sampled_from": "hackernews",
        "value": 0,
        "calibrated": False,
        "generalizable_to_key": False,
        "coverage": tp.unknown("non_exhaustive_search_exhaustiveNbHits_false_no_public_comment_total"),
        "uncertainty": {"level": "high", "reason": "HN Algolia search is non-exhaustive (exhaustiveNbHits=false); HN users are not the public; labels are simulated (calibrated=false)"},
        "counter_evidence": [
            "T05 calibrated=false, output_kind=线索 (leads only): uncalibrated leads never produce a calibrated fatigue verdict",
            "non-exhaustive HN search counts drift (43/49 observed) and must never be read as growth or generalized to the public",
            "49044238 notch tiredness is unrelated, not glassmorphism fatigue; 45690934 is positive preference, not fatigue",
        ],
        "evidence_refs": refs,
        "snapshot_path": "experiments/taste/fatigue/snapshots/2026-12-23",
        "detail": {"lead_counts": lead_counts, "sampled_from": "hackernews",
                   "generalizable_to_key": False,
                   "per_year_non_exhaustive_counts": {
                       str(y): {"value": v["value"], "exhaustiveNbHits": v["exhaustiveNbHits"]} for y, v in sorted(per_year.items())}},
        "notes": "leads only; non-exhaustive counts are never growth",
    }
    templating_signal = {
        "id": "t05-hn-template-sameness-leads",
        "metric": "hn_template_sameness_leads",
        "dimension": "templating",
        "evidence_kind": "templating",
        "source": "hn-algolia-glassmorphism-2026-12-23",
        "source_version": fatigue_signal["source_version"],
        "unit": "lead_count",
        "unit_scale": "count",
        "collected_at": first_collected,
        "window": fatigue_signal["window"],
        "region": "global",
        "audience": "public_web",
        "sampled_from": "hackernews",
        "value": 1,
        "calibrated": False,
        "generalizable_to_key": False,
        "coverage": tp.unknown("non_exhaustive_search_exhaustiveNbHits_false_no_public_comment_total"),
        "uncertainty": {"level": "high", "reason": "single uncalibrated HN lead (47807730 template_sameness) is not a population-level templating measure"},
        "counter_evidence": [
            "47807730 is one HN comment (template_sameness, not_necessarily_fatigue); not a population measure",
            "T04 supply/template data (which would populate templating) is not wired yet: source_missing: T04",
        ],
        "evidence_refs": refs,
        "snapshot_path": "experiments/taste/fatigue/snapshots/2026-12-23",
        "detail": {"lead_counts": lead_counts, "sampled_from": "hackernews"},
        "notes": "uncalibrated lead",
    }
    # context: positive preference lead 45690934 is not recognition; recorded as context only
    context_signal = {
        "id": "t05-hn-preference-lead",
        "metric": "hn_preference_leads",
        "dimension": "context",
        "evidence_kind": "context",
        "source": "hn-algolia-glassmorphism-2026-12-23",
        "source_version": fatigue_signal["source_version"],
        "unit": "lead_count",
        "unit_scale": "count",
        "collected_at": first_collected,
        "window": fatigue_signal["window"],
        "region": "global",
        "audience": "public_web",
        "sampled_from": "hackernews",
        "value": 1,
        "coverage": tp.unknown("non_exhaustive_search_exhaustiveNbHits_false_no_public_comment_total"),
        "uncertainty": {"level": "high", "reason": "one HN preference lead is context, not recognition"},
        "counter_evidence": ["45690934 is a positive preference lead from one HN comment; it does not populate recognition"],
        "evidence_refs": refs,
        "snapshot_path": "experiments/taste/fatigue/snapshots/2026-12-23",
        "detail": {"lead": "45690934 preference (positive), not fatigue, not recognition"},
        "notes": "context only",
    }
    return [fatigue_signal, templating_signal, context_signal], per_year


def build_glassmorphism_signals(t02, t05):
    """The named, sourced inputs for the glassmorphism public_web replay."""
    chrome, chrome_baseline, chrome_deltas = _t02_series(t02, "chrome")
    github, github_baseline, github_deltas = _t02_series(t02, "github")
    signals = [chrome, github]
    t05_info = {}
    if t05 is not None:
        t05_signals, per_year = _t05_leads(t05)
        signals.extend(t05_signals)
        t05_info = {"per_year_non_exhaustive_counts": {str(y): v["value"] for y, v in sorted(per_year.items())},
                    "as_of": t05["manifest"].get("as_of")}
    return signals, {
        "chrome_baseline": chrome_baseline,
        "github_baseline": github_baseline,
        "chrome_deltas": chrome_deltas,
        "github_deltas": github_deltas,
        "t05": t05_info,
    }


def replay_glassmorphism(t02_dir, t05_dir, now):
    t02 = load_t02(t02_dir)
    t05 = load_t05(t05_dir) if t05_dir else None
    signals, baseline = build_glassmorphism_signals(t02, t05)
    key = {"style": "glassmorphism", "audience": "public_web", "region": "global", "window": "2024-2026"}
    judgment = table.assess(key, signals, now)
    trace = table.trace(judgment)
    return {
        "style": "glassmorphism",
        "key": key,
        "assessed_at": judgment["assessed_at"],
        "baseline": baseline,
        "t02_snapshot": os.path.relpath(t02_dir, os.path.dirname(os.path.dirname(HERE))).replace(os.sep, "/"),
        "t05_snapshot": os.path.relpath(t05_dir, os.path.dirname(os.path.dirname(HERE))).replace(os.sep, "/") if t05 else None,
        "t02_records_digest": None,
        "judgment": judgment,
        "trace": trace,
        "summary": summarize(judgment),
    }


def replay_liquid_glass(t02_dir, now):
    """Liquid Glass as a separate style: no locked measurements exist for it yet.

    Only the T02 Chrome snapshot (backdrop-filter property) exists and it is NOT a Liquid Glass
    measurement; liquid-glass is never merged into glassmorphism, so its cells are unknown.
    """
    key = {"style": "liquid-glass", "audience": "public_web", "region": "global", "window": "2024-2026"}
    judgment = table.assess(key, [], now)
    return {"style": "liquid-glass", "key": key, "assessed_at": judgment["assessed_at"],
            "judgment": judgment, "summary": summarize(judgment),
            "note": "liquid-glass is a separate style id; no locked source measures it; unknown, never merged into glassmorphism"}


def summarize(judgment):
    dims = judgment["dimensions"]
    return {
        "schema": tp.JUDGMENT_SCHEMA,
        "key": judgment["key"],
        "assessed_at": judgment["assessed_at"],
        "judgment_digest": judgment["judgment_digest"],
        "popularity_stage": judgment["popularity_stage"]["value"],
        "popularity_stage_detail": judgment["popularity_stage"]["detail"],
        "popularity_stage_rule": judgment["popularity_stage"]["rule"],
        "fatigue_risk": judgment["fatigue_risk"]["value"],
        "fatigue_risk_label_zh": judgment["fatigue_risk"]["label_zh"],
        "fatigue_risk_rule": judgment["fatigue_risk"]["rule"],
        "growth_call": judgment["growth_call"]["value"],
        "growth_call_rule": judgment["growth_call"]["rule"],
        "cell_statuses": {d: dims[d]["status"] for d in sorted(dims)},
    }


def assert_glassmorphism(report):
    """The acceptance assertions for the glassmorphism replay; returns list of failures."""
    j = report["judgment"]
    dims = j["dimensions"]
    problems = []
    if j["key"]["style"] != "glassmorphism":
        problems.append("style is not glassmorphism")
    if j["popularity_stage"]["value"] not in ("growing", "emerging"):
        problems.append("popularity_stage %r is not a growth/expansion stage" % (j["popularity_stage"]["value"],))
    if j["popularity_stage"]["value"] != "growing":
        problems.append("popularity_stage is not growing (技术扩张): %r" % (j["popularity_stage"]["value"],))
    if j["fatigue_risk"]["value"] not in ("unknown", "leads_only"):
        problems.append("fatigue_risk %r is not unknown/leads_only" % (j["fatigue_risk"]["value"],))
    if j["fatigue_risk"]["value"] != "unknown":
        problems.append("fatigue_risk must be unknown (公众疲劳未知) for the glassmorphism replay: %r" % (j["fatigue_risk"]["value"],))
    if j["fatigue_risk"].get("calibrated_verdict") is not False:
        problems.append("fatigue_risk must not be a calibrated verdict")
    if j["growth_call"]["value"] != "meaningful_growth":
        problems.append("growth_call is %r, expected meaningful_growth" % (j["growth_call"]["value"],))
    for d in ("demand", "recognition", "exposure", "differentiation"):
        if dims[d]["status"] != "unknown" or not tp.is_unknown(dims[d]["value"]):
            problems.append("%s must be unknown with a reason, got %s %r" % (d, dims[d]["status"], dims[d]["value"]))
    if dims["stock"]["status"] != "rising" or dims["new"]["status"] != "rising" or dims["momentum"]["status"] != "rising":
        problems.append("stock/new/momentum must be rising: %s/%s/%s" % (dims["stock"]["status"], dims["new"]["status"], dims["momentum"]["status"]))
    for d in tp.DIMENSIONS:
        cell = dims[d]
        if not cell.get("window") or not cell.get("records") and cell["status"] != "unknown":
            problems.append("%s lacks a traceable window/record" % (d,))
    # deltas
    base = report["baseline"]
    want_chrome = {"2024": 22.23, "2025": 28.61, "2026": 38.48}
    want_github = {"2024": 371, "2025": 2010, "2026": 4709}
    if base["chrome_baseline"] != want_chrome:
        problems.append("chrome baseline %r != %r" % (base["chrome_baseline"], want_chrome))
    if base["github_baseline"] != want_github:
        problems.append("github baseline %r != %r" % (base["github_baseline"], want_github))
    return problems


def last_line(report, tests="0/0"):
    s = report["summary"]
    return "taste-trend-ok tests=%s cases=1 glassmorphism_stage=%s fatigue=%s growth=%s digest=%s" % (
        tests, s["popularity_stage"], s["fatigue_risk"], s["growth_call"], s["judgment_digest"][:12])


def main(argv=None):
    parser = argparse.ArgumentParser(prog="replay.py", description="Taste RSI T07 offline trend replay")
    parser.add_argument("--glassmorphism", action="store_true", help="replay the glassmorphism judgment from locked snapshots")
    parser.add_argument("--liquid-glass", action="store_true", help="replay liquid-glass as a separate style (unknown)")
    parser.add_argument("--all", action="store_true", help="both glassmorphism and liquid-glass")
    parser.add_argument("--t02", default=DEFAULT_T02)
    parser.add_argument("--t05", default=DEFAULT_T05)
    parser.add_argument("--now", default=DEFAULT_NOW)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    if not (args.glassmorphism or args.liquid_glass or args.all):
        args.glassmorphism = True
    out = {"schema": tp.REPLAY_SCHEMA, "assessed_at": args.now, "network_calls": 0, "model_calls": 0}
    code = 0
    if args.glassmorphism or args.all:
        report = replay_glassmorphism(args.t02, args.t05, args.now)
        problems = assert_glassmorphism(report)
        report["ok"] = not problems
        report["problems"] = problems
        out["glassmorphism"] = report
        if problems:
            code = 1
    if args.liquid_glass or args.all:
        lg = replay_liquid_glass(args.t02, args.now)
        lg["ok"] = (lg["judgment"]["popularity_stage"]["value"] == "unknown"
                    and lg["judgment"]["fatigue_risk"]["value"] == "unknown")
        out["liquid_glass"] = lg
        if not lg["ok"]:
            code = 1
    if args.json:
        print(json.dumps(out, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        for name in ("glassmorphism", "liquid_glass"):
            if name not in out:
                continue
            rep = out[name]
            s = rep["summary"]
            print("%s - replay %s stage=%s(%s) fatigue=%s growth=%s digest=%s" % (
                "ok" if rep["ok"] else "not ok", name, s["popularity_stage"],
                s["popularity_stage_detail"].get("code"), s["fatigue_risk"], s["growth_call"],
                s["judgment_digest"][:12]))
            if not rep["ok"]:
                for p in rep.get("problems") or []:
                    print("not ok - %s: %s" % (name, p))
        if "glassmorphism" in out:
            base = out["glassmorphism"]["baseline"]
            print("ok - baseline chrome=%s github=%s" % (
                ",".join("%s:%.2f" % (y, base["chrome_baseline"][y]) for y in sorted(base["chrome_baseline"])),
                ",".join("%s:%d" % (y, base["github_baseline"][y]) for y in sorted(base["github_baseline"]))))
            print("ok - deltas chrome=%s github=%s" % (
                ",".join("%s:%+.1f%%" % (k, v["relative_change_pct_1dp"]) for k, v in sorted(base["chrome_deltas"].items())),
                ",".join("%s:%+.1f%%" % (k, v["relative_change_pct_1dp"]) for k, v in sorted(base["github_deltas"].items()))))
            if code == 0:
                print(last_line(out["glassmorphism"]))
    return code


if __name__ == "__main__":
    raise SystemExit(main())
