#!/usr/bin/env python3
"""Taste RSI T03 (#143): online real-increment demo for ONE cheap source (github-search).

Runs the one-shot collector against the real GitHub Search endpoint, politely (3 requests total,
1.2 s pause between runs, well under the unauthenticated 10/min and 60/h limits), writing into
`experiments/taste/collector/demo/`:

  step 1  daily, day-2026-12-24   -> 1 request, snapshot + cursor committed (ok)
  step 2  daily, same window      -> 0 requests, skipped_fresh (idempotent, no double count)
  step 3  daily, next day window  -> 1 request, a new window unit committed (real increment)
  step 4  daily, +2 days, --crash-after-snapshot -> 1 request, snapshot committed, cursor behind
  step 5  daily, same window, restart -> 0 requests, recovered_adopted (interrupted recovery)
  step 6  replay (offline)        -> 0 requests, recomputes report from state + snapshots

Only total_count and incomplete_results are kept: items are stripped to [] before storing.
The demo never writes outside its own directory; no background task is installed.

  python3 -B experiments/taste/collector/demo_live.py --demo-dir experiments/taste/collector/demo --live
  python3 -B experiments/taste/collector/demo_live.py --demo-dir experiments/taste/collector/demo --offline
"""
from __future__ import annotations

import argparse
import copy
import json
import os
import shutil
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import collect  # noqa: E402

REGISTRY_PATH = os.path.join(HERE, "sources.json")
STEP_PAUSE_SECONDS = 1.2


def demo_registry():
    """sources.json restricted to the one cheap source: github-search."""
    registry = copy.deepcopy(collect.load_registry(REGISTRY_PATH))
    keep = [s for s in registry["sources"] if s["id"] == "github-search"]
    registry["sources"] = keep
    registry["notes"] = list(registry.get("notes", [])) + [
        "demo registry: github-search only (one cheap source; 3 live requests in total)"
    ]
    return registry


def _write_json(path, doc):
    collect.atomic_write_json(path, doc)


def _summary_row(step, cadence, now, report, requests_delta, bytes_delta):
    return {
        "step": step, "cadence": cadence, "now": now,
        "counts": report.get("counts"), "crashed": bool(report.get("crashed")),
        "requests_this_run": requests_delta, "bytes_this_run": bytes_delta,
        "units": [{k: u.get(k) for k in ("key", "source", "outcome", "value", "stale", "reason", "recovered")}
                  for u in report.get("units", [])],
    }


def run_live(demo_dir, pause=STEP_PAUSE_SECONDS, sleep_fn=time.sleep, now=None, fetcher=None):
    if os.path.isdir(demo_dir):
        shutil.rmtree(demo_dir)
    os.makedirs(demo_dir)
    state_dir = os.path.join(demo_dir, "state")
    registry = demo_registry()
    registry_path = os.path.join(demo_dir, "registry.json")
    _write_json(registry_path, registry)

    real_now = now or collect.utc_now_iso()
    # deterministic window instants: today, today+1 day, today+2 days (the demo runs on one day
    # but advances --now so each run addresses a new daily window; step 3 is a genuine re-query).
    from datetime import timedelta
    base = collect.taste.parse_instant(real_now)
    day0 = base.strftime("%Y-%m-%dT%H:%M:%SZ")
    day0_later = (base + timedelta(hours=1, minutes=2)).strftime("%Y-%m-%dT%H:%M:%SZ")
    day1 = (base + timedelta(days=1)).strftime("%Y-%m-%dT%H:%M:%SZ")
    day2 = (base + timedelta(days=2)).strftime("%Y-%m-%dT%H:%M:%SZ")
    day2_later = (base + timedelta(days=2, minutes=5)).strftime("%Y-%m-%dT%H:%M:%SZ")

    steps = []
    first_request = True

    def paced_fetcher(url):
        nonlocal first_request
        if not first_request:
            sleep_fn(pause)
        first_request = False
        return fetcher(url)

    fetcher = fetcher or collect.history.urllib_fetcher

    def do_run(step, cadence, when, **kwargs):
        before = len(collect.read_ledger(state_dir))
        before_bytes = sum(r.get("bytes", 0) for r in collect.read_ledger(state_dir))
        try:
            report = collect.run_collector(
                registry=registry, state_dir=state_dir, out_dir=state_dir, cadence=cadence,
                now=when, fetcher=paced_fetcher, dry_run=False, **kwargs)
        except collect.SimulatedCrash as exc:
            after = collect.read_ledger(state_dir)
            report = {"counts": {"simulated_crash": 1}, "units": [],
                      "crashed": True, "crash": {"code": exc.code, "key": exc.key,
                                                 "snapshot_committed": True, "cursor_advanced": False}}
            steps.append(_summary_row(step, cadence, when, report, len(after) - before,
                                      sum(r.get("bytes", 0) for r in after) - before_bytes))
            return report
        after = collect.read_ledger(state_dir)
        steps.append(_summary_row(step, cadence, when, report, len(after) - before,
                                  sum(r.get("bytes", 0) for r in after) - before_bytes))
        return report

    r1 = do_run(1, "daily", day0)
    r2 = do_run(2, "daily", day0_later)
    r3 = do_run(3, "daily", day1)
    r4 = do_run(4, "daily", day2, crash_after_snapshot=True)
    r5 = do_run(5, "daily", day2_later)
    replay = collect.replay_state(registry=registry, state_dir=state_dir, out_dir=state_dir,
                                  cadence="daily", now=day2)

    ledger = collect.read_ledger(state_dir)
    _write_json(os.path.join(demo_dir, "report.json"), replay)
    with open(os.path.join(demo_dir, "ledger.jsonl"), "w", encoding="utf-8") as handle:
        for row in ledger:
            handle.write(json.dumps(row, sort_keys=True, separators=(",", ":"), ensure_ascii=False) + "\n")
    summary = {
        "schema": "harness.taste.collector.demo-summary/v1",
        "issue": 143,
        "online": True,
        "configured_online": True,
        "executed_at_utc": collect.utc_now_iso(),
        "source": "github-search",
        "endpoint": "https://api.github.com/search/repositories",
        "query": "glassmorphism in:name,description fork:false created:YYYY-07-01..YYYY-11-30",
        "steps": steps,
        "ledger": {
            "requests": len(ledger), "bytes": sum(r.get("bytes", 0) for r in ledger),
            "tokens": sum(int(r.get("tokens") or 0) for r in ledger),
            "cost_usd": sum(float(r.get("cost_usd") or 0.0) for r in ledger),
            "human_minutes": sum(float(r.get("human_minutes") or 0.0) for r in ledger),
        },
        "replay": {
            "offline": True, "network_calls": replay["budget"]["network_calls"],
            "counts": replay["counts"], "invariants": replay["invariants"],
            "report_digest": replay["report_digest"],
        },
        "checks": {
            "run1_fetched": (r1.get("counts") or {}).get("ok") == 1,
            "run2_skipped_fresh_zero_requests": (r2.get("counts") or {}).get("skipped_fresh") == 1,
            "run3_new_window_fetched": (r3.get("counts") or {}).get("ok") == 1,
            "run4_crashed_after_snapshot": bool(r4.get("crashed")),
            "run5_recovered_without_refetch": (r5.get("counts") or {}).get("recovered_adopted") == 1,
            "replay_zero_network": replay["budget"]["network_calls"] == 0,
            "zero_tokens_cost_human": (
                sum(int(r.get("tokens") or 0) for r in ledger) == 0
                and sum(float(r.get("cost_usd") or 0.0) for r in ledger) == 0.0
                and sum(float(r.get("human_minutes") or 0.0) for r in ledger) == 0.0),
        },
        "limits": [
            "Unauthenticated GitHub Search: 10 requests/minute, 60/hour; 3 live requests total, 1.2 s apart.",
            "Run 3 and run 4 were executed with --now advanced by +1 and +2 days to address new daily windows; the counts are real responses at execution time.",
            "created: filters repository creation time; name/description match today's text; not adoption, not user preference.",
            "Only total_count and incomplete_results are stored; items are sanitized to [] before the snapshot is written.",
            "No scheduler is installed; no model was called.",
        ],
    }
    _write_json(os.path.join(demo_dir, "summary.json"), summary)
    return summary


def run_offline(demo_dir):
    """Rebuild report.json from the committed demo state; zero network."""
    registry_path = os.path.join(demo_dir, "registry.json")
    state_dir = os.path.join(demo_dir, "state")
    registry = collect.load_registry(registry_path)
    replay = collect.replay_state(registry=registry, state_dir=state_dir, out_dir=demo_dir,
                                  cadence="daily", now=None)
    with open(os.path.join(demo_dir, "ledger.jsonl"), "w", encoding="utf-8") as handle:
        for row in collect.read_ledger(state_dir):
            handle.write(json.dumps(row, sort_keys=True, separators=(",", ":"), ensure_ascii=False) + "\n")
    return replay


def main(argv=None):
    parser = argparse.ArgumentParser(prog="demo_live.py", description="Taste RSI T03 online real-increment demo")
    parser.add_argument("--demo-dir", default=os.path.join(HERE, "demo"))
    parser.add_argument("--live", action="store_true", help="run the online demo (real requests)")
    parser.add_argument("--offline", action="store_true", help="replay only from committed demo state")
    args = parser.parse_args(argv)
    if args.offline and not args.live:
        replay = run_offline(args.demo_dir)
        print(json.dumps({"ok": all(replay["invariants"].values()), "offline": True,
                          "counts": replay["counts"], "report_digest": replay["report_digest"]},
                         indent=2, sort_keys=True))
        return 0 if all(replay["invariants"].values()) else 1
    summary = run_live(args.demo_dir)
    print(json.dumps({"ok": all(summary["checks"].values()), "checks": summary["checks"],
                      "ledger": summary["ledger"], "replay": summary["replay"]},
                     indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
