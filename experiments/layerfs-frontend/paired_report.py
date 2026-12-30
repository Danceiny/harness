"""Emit a sanitized paired-interleave report from a private paired.json.

Only allowlisted fields are copied.  Scratch roots, command lines, stderr and
process names stay in the private run.  The report keeps raw per-round values,
proves the schedule was paired and interleaved (both orders per pair, order
recorded every round), and reports ranges without inventing percentiles or
significance when the sample is small.

    python3 paired_report.py ROOT/paired.json [--min-samples-for-median 5]
"""

import json
import math
from pathlib import Path
import re
import sys

from failure import FAILURE_CATEGORIES, OK, summarize_failures

# A leak is a home-directory path, an e-mail address, or any absolute path that
# came from the private scratch root.  The patterns are intentionally narrow.
_LEAK_PATTERNS = (
    re.compile(r"/Users/[A-Za-z0-9._-]+/"),
    re.compile(r"/home/[A-Za-z0-9._-]+/"),
    re.compile(r"[\w.+-]+@[\w-]+\.(?:com|org|net|io|cn)\b"),
)


def _finite(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value)


def _summary(values, min_samples_for_median=5):
    clean = [v for v in values if _finite(v)]
    out = {"n": len(clean), "min": None, "max": None, "median": None, "range": None}
    if clean:
        out["min"] = min(clean)
        out["max"] = max(clean)
        out["range"] = [min(clean), max(clean)]
    if len(clean) >= min_samples_for_median:
        ordered = sorted(clean)
        middle = len(ordered) // 2
        out["median"] = (
            ordered[middle]
            if len(ordered) % 2
            else (ordered[middle - 1] + ordered[middle]) / 2
        )
    return out


def _clean_pressure(sampling):
    """Copy only allowlisted sampler fields; mark measured vs unmeasured honestly."""
    if not isinstance(sampling, dict):
        return {"status": "not_measured", "reason": "no sampling"}
    memory = sampling.get("memory", {})
    tree = sampling.get("process_tree", {})
    host = sampling.get("host", {})
    out_memory = {
        "measured": bool(memory.get("measured")),
        "method": memory.get("method"),
        "sampling_period_s": memory.get("sampling_period_s"),
        "samples": memory.get("samples"),
        "host_free_pct_min": memory.get("host_free_pct_min"),
        "host_free_pct_max": memory.get("host_free_pct_max"),
        "host_free_pct_mean": memory.get("host_free_pct_mean"),
        "host_free_bytes_min": memory.get("host_free_bytes_min"),
        "swap_used_bytes_max": memory.get("swap_used_bytes_max"),
        "swap_total_bytes": memory.get("swap_total_bytes"),
        "total_bytes": memory.get("total_bytes"),
        "note": memory.get("note"),
        "reason": memory.get("reason"),
    }
    out_tree = {
        "measured": bool(tree.get("measured")),
        "method": tree.get("method"),
        "sampling_period_s": tree.get("sampling_period_s"),
        "samples": tree.get("samples"),
        "baseline_rss_bytes": tree.get("baseline_rss_bytes"),
        "peak_rss_bytes": tree.get("peak_rss_bytes"),
        "peak_delta_bytes": tree.get("peak_delta_bytes"),
        "peak_processes": tree.get("peak_processes"),
        "detached_included": tree.get("detached_included"),
        "shared_page_risk": tree.get("shared_page_risk"),
        "reason": tree.get("reason"),
    }
    out_host = {
        "cpus": host.get("cpus"),
        "loadavg_start": host.get("loadavg_start"),
        "loadavg_end": host.get("loadavg_end"),
        "load1_min": host.get("load1_min"),
        "load1_max": host.get("load1_max"),
        "processes_total_max": host.get("processes_total_max"),
        "other_processes_max": host.get("other_processes_max"),
        "other_processes_cpu_over_10pct_max": host.get("other_processes_cpu_over_10pct_max"),
        "other_rss_bytes_max": host.get("other_rss_bytes_max"),
        "other_tasks_note": host.get("other_tasks_note"),
    }
    return {
        "status": sampling.get("status", "not_measured"),
        "memory": out_memory,
        "process_tree": out_tree,
        "host": out_host,
    }


def _clean_disk(disk):
    if not isinstance(disk, dict) or "baseline" not in disk:
        return {"physical_attribution": "unknown", "reason": "no disk snapshot"}
    trees = {}
    for label, row in (disk.get("trees") or {}).items():
        if not isinstance(row, dict):
            continue
        trees[str(label)] = {
            "before_logical_bytes": row.get("before_logical_bytes"),
            "after_logical_bytes": row.get("after_logical_bytes"),
            "before_allocated_bytes": row.get("before_allocated_bytes"),
            "after_allocated_bytes": row.get("after_allocated_bytes"),
            "logical_delta_bytes": row.get("logical_delta_bytes"),
            "allocated_delta_bytes": row.get("allocated_delta_bytes"),
            "files_after": row.get("files_after"),
            "directories_after": row.get("directories_after"),
            "skipped_mounts": row.get("skipped_mounts"),
        }
    return {
        "method": disk.get("method"),
        "baseline": disk.get("baseline"),
        "after": disk.get("after"),
        "whole_fs_free_space_change_bytes": disk.get("whole_fs_free_space_change_bytes"),
        "logical_growth_bytes": disk.get("logical_growth_bytes"),
        "allocated_growth_bytes": disk.get("allocated_growth_bytes"),
        "same_filesystem": disk.get("same_filesystem"),
        "isolated_volume": disk.get("isolated_volume"),
        "physical_attribution": disk.get("physical_attribution", "unknown"),
        "attribution_note": disk.get("attribution_note"),
        "attribution_reason": disk.get("attribution_reason"),
        "trees": trees,
    }


def _prove_interleaved(schedule, rows):
    """Verify the recorded rows actually ran the scheduled order, both orders per pair."""
    by_key = {}
    for row in rows:
        by_key.setdefault((row.get("pair"), row.get("round")), []).append(row)
    orders_by_pair = {}
    scheduled_rounds = {}
    problems = []
    for plan in schedule:
        key = (plan["pair"], plan["round"])
        scheduled_rounds[plan["pair"]] = scheduled_rounds.get(plan["pair"], 0) + 1
        executed = sorted(by_key.get(key, []), key=lambda r: r.get("position", 0))
        executed_order = [r.get("arm") for r in executed]
        if executed_order != plan["order"]:
            problems.append(f"{key}: scheduled {plan['order']} executed {executed_order}")
        orders_by_pair.setdefault(plan["pair"], {})
        orders_by_pair[plan["pair"]].setdefault(tuple(executed_order), 0)
        orders_by_pair[plan["pair"]][tuple(executed_order)] += 1
    both_orders = {
        pair: sorted(list(o) for o in counts) for pair, counts in orders_by_pair.items()
    }
    for pair, orders in both_orders.items():
        if scheduled_rounds.get(pair, 0) >= 2:
            distinct = {tuple(o) for o in orders}
            if len(distinct) < 2:
                problems.append(f"{pair}: only one order ran ({orders})")
    return {
        "paired": not problems,
        "scheduled_runs": len(schedule),
        "executed_runs": len(rows),
        "orders_per_pair": both_orders,
        "problems": problems,
    }


def build_report(raw, min_samples_for_median=5):
    meta = raw.get("meta", {})
    schedule = raw.get("schedule", [])
    rows = raw.get("rows", [])
    sanitized_rows = []
    for row in rows:
        sampling = _clean_pressure(row.get("sampling"))
        disk = _clean_disk(row.get("disk"))
        sanitized_rows.append(
            {
                "pair": row.get("pair"),
                "round": row.get("round"),
                "arm": row.get("arm"),
                "position": row.get("position"),
                "started_utc": row.get("started_utc"),
                "ended_utc": row.get("ended_utc"),
                "duration_s": row.get("duration_s"),
                "exit_code": row.get("exit_code"),
                "timed_out": bool(row.get("timed_out")),
                "category": row.get("category"),
                "stage": row.get("stage"),
                "prep_s": row.get("prep_s"),
                "build_s": row.get("build_s"),
                "total_s": row.get("total_s"),
                "worker_s": row.get("worker_s"),
                "child_cpu_s": row.get("child_cpu_s"),
                "builds_min": row.get("builds_min"),
                "equivalent": row.get("equivalent"),
                "sampling": sampling,
                "disk": disk,
            }
        )
    failures = summarize_failures(sanitized_rows)
    # Per pair-arm aggregates over successful rounds only; failed rounds still count in failures.
    aggregates = {}
    for row in sanitized_rows:
        key = f"{row['pair']}:{row['arm']}"
        bucket = aggregates.setdefault(key, {"ok": [], "failed": []})
        if row["category"] == OK:
            bucket["ok"].append(row)
        else:
            bucket["failed"].append(row)
    aggregates_out = {}
    for key, bucket in sorted(aggregates.items()):
        ok_rows = bucket["ok"]
        aggregates_out[key] = {
            "rounds_ok": len(ok_rows),
            "rounds_failed": len(bucket["failed"]),
            "prep_s": _summary([r["prep_s"] for r in ok_rows], min_samples_for_median),
            "build_s": _summary([r["build_s"] for r in ok_rows], min_samples_for_median),
            "total_s": _summary([r["total_s"] for r in ok_rows], min_samples_for_median),
            "child_cpu_s": _summary([r["child_cpu_s"] for r in ok_rows], min_samples_for_median),
            "prep_s_raw": [r["prep_s"] for r in ok_rows],
            "build_s_raw": [r["build_s"] for r in ok_rows],
            "total_s_raw": [r["total_s"] for r in ok_rows],
            "child_cpu_s_raw": [r["child_cpu_s"] for r in ok_rows],
            "memory_peak_delta_bytes_raw": [
                r["sampling"]["process_tree"].get("peak_delta_bytes")
                for r in ok_rows
                if r["sampling"]["process_tree"].get("measured")
            ],
            "memory_host_free_pct_min_raw": [
                r["sampling"]["memory"].get("host_free_pct_min")
                for r in ok_rows
                if r["sampling"]["memory"].get("measured")
            ],
            "disk_logical_growth_bytes_raw": [
                r["disk"].get("logical_growth_bytes")
                for r in ok_rows
                if r["disk"].get("logical_growth_bytes") is not None
            ],
            "disk_allocated_growth_bytes_raw": [
                r["disk"].get("allocated_growth_bytes")
                for r in ok_rows
                if r["disk"].get("allocated_growth_bytes") is not None
            ],
            "disk_physical_consumed_bytes_raw": [
                r["disk"].get("whole_fs_free_space_change_bytes")
                for r in ok_rows
                if r["disk"].get("physical_attribution") == "known"
            ],
            "disk_whole_fs_free_space_change_bytes_raw": [
                r["disk"].get("whole_fs_free_space_change_bytes")
                for r in ok_rows
            ],
            "disk_logical_delta_bytes_raw": [
                r["disk"]["trees"].get("arm", {}).get("logical_delta_bytes")
                for r in ok_rows
            ],
            "disk_store_logical_delta_bytes_raw": [
                r["disk"]["trees"].get("store", {}).get("logical_delta_bytes")
                for r in ok_rows
                if "store" in r["disk"].get("trees", {})
            ],
        }
    # Paired per-round differences, only between rounds where both arms of a pair succeeded.
    by_pair_round = {}
    for row in sanitized_rows:
        if row["category"] == OK:
            by_pair_round.setdefault((row["pair"], row["round"]), {})[row["arm"]] = row
    resource_diffs = {}
    for (pair, round_index), arms in sorted(by_pair_round.items()):
        if len(arms) != 2:
            continue
        a = arms.get(pair.split("-vs-")[0])
        b = arms.get(pair.split("-vs-")[1])
        if a is None or b is None:
            continue
        if not (a["sampling"]["process_tree"].get("measured") and b["sampling"]["process_tree"].get("measured")):
            continue
        resource_diffs.setdefault(pair, []).append(
            {
                "round": round_index,
                "order": [r["arm"] for r in sorted(arms.values(), key=lambda r: r.get("position", 0))],
                "memory_peak_delta_bytes_diff": (
                    (a["sampling"]["process_tree"].get("peak_delta_bytes") or 0)
                    - (b["sampling"]["process_tree"].get("peak_delta_bytes") or 0)
                ),
                "child_cpu_s_diff": (
                    (a["child_cpu_s"] - b["child_cpu_s"])
                    if _finite(a["child_cpu_s"]) and _finite(b["child_cpu_s"])
                    else None
                ),
                "disk_logical_bytes_diff": (
                    (a["disk"]["after"].get("tree_logical_bytes") or 0)
                    - (b["disk"]["after"].get("tree_logical_bytes") or 0)
                    if a["disk"].get("after") and b["disk"].get("after")
                    else None
                ),
            }
        )
    resource_out = {}
    for pair, diffs in resource_diffs.items():
        first_arm, second_arm = pair.split("-vs-")
        resource_out[pair] = {
            "definition": f"{first_arm} minus {second_arm}, positive means {first_arm} is larger/slower",
            "pairs_ok": len(diffs),
            "memory_peak_delta_bytes_diff": _summary(
                [d["memory_peak_delta_bytes_diff"] for d in diffs], min_samples_for_median
            ),
            "child_cpu_s_diff": _summary(
                [d["child_cpu_s_diff"] for d in diffs], min_samples_for_median
            ),
            "disk_logical_bytes_diff": _summary(
                [d["disk_logical_bytes_diff"] for d in diffs], min_samples_for_median
            ),
            "per_round": [
                {"round": d["round"], "order": d["order"],
                 "memory_peak_delta_bytes_diff": d["memory_peak_delta_bytes_diff"],
                 "child_cpu_s_diff": d["child_cpu_s_diff"],
                 "disk_logical_bytes_diff": d["disk_logical_bytes_diff"]}
                for d in diffs
            ],
        }
    paired_diffs = {}
    for (pair, round_index), arms in sorted(by_pair_round.items()):
        if len(arms) != 2:
            continue
        a, b = list(arms)
        first, second = arms[a], arms[b]
        key = f"{pair}"
        paired_diffs.setdefault(key, []).append(
            {
                "round": round_index,
                "order": [first["arm"], second["arm"]],
                "total_s_diff": (
                    (first["total_s"] - second["total_s"])
                    if _finite(first["total_s"]) and _finite(second["total_s"])
                    else None
                ),
                "prep_s_diff": (
                    (first["prep_s"] - second["prep_s"])
                    if _finite(first["prep_s"]) and _finite(second["prep_s"])
                    else None
                ),
                "build_s_diff": (
                    (first["build_s"] - second["build_s"])
                    if _finite(first["build_s"]) and _finite(second["build_s"])
                    else None
                ),
            }
        )
    paired_out = {}
    for pair, diffs in paired_diffs.items():
        first_arm, second_arm = pair.split("-vs-")
        for d in diffs:
            # Express the difference as first_arm minus second_arm regardless of run order.
            if d["order"][0] != first_arm:
                for field in ("total_s_diff", "prep_s_diff", "build_s_diff"):
                    if _finite(d[field]):
                        d[field] = -d[field]
        paired_out[pair] = {
            "first_arm": first_arm,
            "second_arm": second_arm,
            "difference_definition": f"{first_arm} minus {second_arm}, positive means {first_arm} is slower",
            "pairs_ok": len(diffs),
            "total_s_diff": _summary([d["total_s_diff"] for d in diffs], min_samples_for_median),
            "prep_s_diff": _summary([d["prep_s_diff"] for d in diffs], min_samples_for_median),
            "build_s_diff": _summary([d["build_s_diff"] for d in diffs], min_samples_for_median),
            "per_round": [
                {"round": d["round"], "order": d["order"], "total_s_diff": d["total_s_diff"],
                 "prep_s_diff": d["prep_s_diff"], "build_s_diff": d["build_s_diff"]}
                for d in diffs
            ],
        }
    interpretation = {
        "percentiles_computed": False,
        "significance_test": None,
        "percentile_note": (
            f"medians appear only when a cell has at least {min_samples_for_median} successful "
            "samples; fewer samples report the raw range and raw per-round values only"
        ),
        "discount_centered": False,
        "speedup_claim": None,
        "reason": (
            "this round measures paired interleaved orders, memory and disk; it does not claim "
            "a speedup or resource saving ratio unless the sample clears the stated minimum"
        ),
    }
    report = {
        "meta": {
            "created_utc": meta.get("created_utc"),
            "seed": meta.get("seed"),
            "rounds": meta.get("rounds"),
            "alternate": meta.get("alternate"),
            "pairs": meta.get("pairs"),
            "workers": meta.get("workers"),
            "timeout_s": meta.get("timeout_s"),
            "co_tenant_note": meta.get("co_tenant_note"),
            "tools": {
                "platform": meta.get("tools", {}).get("platform"),
                "machine": meta.get("tools", {}).get("machine"),
                "cpus": meta.get("tools", {}).get("cpus"),
                "node": meta.get("tools", {}).get("node"),
                "npm": meta.get("tools", {}).get("npm"),
                "layerfs": meta.get("tools", {}).get("layerfs"),
            },
        },
        "schedule": [
            {"round": p.get("round"), "pair": p.get("pair"), "arms": p.get("arms"), "order": p.get("order")}
            for p in schedule
        ],
        "interleaving": _prove_interleaved(schedule, sanitized_rows),
        "rows": sanitized_rows,
        "failures": failures,
        "failure_categories": list(FAILURE_CATEGORIES),
        "aggregates": aggregates_out,
        "paired_differences": paired_out,
        "paired_resource_differences": resource_out,
        "interpretation": interpretation,
    }
    return report


def leak_scan(text):
    """Return matches that look like private paths or addresses."""
    found = []
    for pattern in _LEAK_PATTERNS:
        found.extend(m.group(0) for m in pattern.finditer(text))
    return found


def report_text(raw_path, min_samples_for_median=5):
    raw = json.loads(Path(raw_path).read_text())
    report = build_report(raw, min_samples_for_median=min_samples_for_median)
    text = json.dumps(report, indent=2, sort_keys=False)
    leaks = leak_scan(text)
    if leaks:
        raise ValueError(f"refusing to emit a report that leaks private data: {len(leaks)} match(es)")
    return report, text


if __name__ == "__main__":
    import argparse

    parser = argparse.ArgumentParser()
    parser.add_argument("raw", type=Path)
    parser.add_argument("--min-samples-for-median", type=int, default=5)
    args = parser.parse_args()
    report, text = report_text(args.raw, args.min_samples_for_median)
    print(text)
