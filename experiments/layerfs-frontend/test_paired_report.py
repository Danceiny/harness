import json
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase

from interleave import schedule
from paired_report import build_report, report_text


def _sampling():
    return {
        "status": "measured",
        "memory": {
            "measured": True,
            "method": "vm_stat + memory_pressure + sysctl vm.swapusage",
            "sampling_period_s": 0.5,
            "samples": 120,
            "host_free_pct_min": 21.0,
            "host_free_pct_max": 33.0,
            "host_free_pct_mean": 27.0,
            "host_free_bytes_min": 402653184,
            "swap_used_bytes_max": 30000000000,
            "swap_total_bytes": 32212254720,
            "total_bytes": 34359738368,
            "note": "note",
        },
        "process_tree": {
            "measured": True,
            "method": "ps ...",
            "sampling_period_s": 1.0,
            "samples": 60,
            "baseline_rss_bytes": 100000,
            "peak_rss_bytes": 900000,
            "peak_delta_bytes": 800000,
            "peak_processes": 42,
            "detached_included": True,
            "shared_page_risk": "double-counts shared pages",
        },
        "host": {
            "cpus": 10,
            "loadavg_start": [60.0, 65.0, 70.0],
            "loadavg_end": [61.0, 66.0, 71.0],
            "load1_min": 60.0,
            "load1_max": 70.0,
            "processes_total_max": 1500,
            "other_processes_max": 1450,
            "other_processes_cpu_over_10pct_max": 6,
            "other_rss_bytes_max": 40000000000,
            "other_tasks_note": "host-wide counts only",
        },
    }


def _disk(known=True):
    return {
        "method": "statvfs + tree walk",
        "baseline": {"fs_free_bytes": 90000000, "fs_total_bytes": 100000000, "tree_logical_bytes": 0, "tree_allocated_bytes": 0},
        "after": {"fs_free_bytes": 80000000, "tree_logical_bytes": 5000000, "tree_allocated_bytes": 6000000, "tree_files": 13000},
        "whole_fs_free_space_change_bytes": 10000000 if known else None,
        "logical_growth_bytes": 5000000 if known else None,
        "allocated_growth_bytes": 6000000 if known else None,
        "same_filesystem": known,
        "isolated_volume": known,
        "physical_attribution": "known" if known else "unknown",
        "attribution_note": "never add per-tree logical sizes as a measured saving",
        "attribution_reason": None if known else "shared host",
        "trees": {
            "arm": {
                "before_logical_bytes": 0,
                "after_logical_bytes": 5000000,
                "before_allocated_bytes": 0,
                "after_allocated_bytes": 6000000,
                "logical_delta_bytes": 5000000,
                "allocated_delta_bytes": 6000000,
                "files_after": 13000,
                "directories_after": 100,
                "skipped_mounts": 0,
            }
        },
    }


def _row(pair, round_index, arm, position, category="ok", total=10.0, prep=4.0, build=6.0):
    ok = category == "ok"
    return {
        "pair": pair,
        "round": round_index,
        "arm": arm,
        "position": position,
        "started_utc": "2026-12-29T20:00:00Z",
        "ended_utc": "2026-12-29T20:00:10Z",
        "duration_s": total,
        "exit_code": 0 if ok else 1,
        "timed_out": category == "timeout",
        "category": category,
        "stage": "done" if ok else "run",
        "prep_s": prep if ok else None,
        "build_s": build if ok else None,
        "total_s": total if ok else None,
        "worker_s": [build, build] if ok else None,
        "child_cpu_s": 20.0 if ok else None,
        "builds_min": 12.0 if ok else None,
        "equivalent": True if ok else None,
        "sampling": _sampling() if ok else {"status": "not_measured", "memory": {}, "process_tree": {}, "host": {}},
        "disk": _disk(known=ok),
        "cleanup_notes": [],
        "stderr_tail": "PRIVATE /Users/someone/scratch path /tmp/private-root/arm",
        "root_rel": "r0-git-vs-layer-git",
    }


def _raw(rows=None, rounds=3):
    pairs = (("git", "layer"),)
    plan = schedule(pairs, rounds, seed=42)
    if rows is None:
        rows = []
        for row_plan in plan:
            for position, arm in enumerate(row_plan["order"]):
                rows.append(_row(row_plan["pair"], row_plan["round"], arm, position))
    return {
        "meta": {
            "created_utc": "2026-12-29T20:00:00Z",
            "seed": 42,
            "rounds": rounds,
            "alternate": True,
            "pairs": [["git", "layer"]],
            "workers": 2,
            "timeout_s": 900,
            "co_tenant_note": "other build was running",
            "tools": {"platform": "Darwin", "machine": "arm64", "cpus": 10, "node": "v26.3.0", "npm": "11.16.0",
                      "layerfs": "layerfs 2.0.1"},
        },
        "schedule": plan,
        "rows": rows,
    }


class PairedReportTest(TestCase):
    def test_paired_interleaving_is_proven_from_recorded_order(self):
        report = build_report(_raw())
        self.assertTrue(report["interleaving"]["paired"])
        self.assertEqual(report["interleaving"]["executed_runs"], 6)
        orders = report["interleaving"]["orders_per_pair"]["git-vs-layer"]
        self.assertEqual(sorted(orders), [["git", "layer"], ["layer", "git"]])
        self.assertEqual(report["schedule"][0]["order"], [report["schedule"][0]["order"][0], report["schedule"][0]["order"][1]])

    def test_executed_order_mismatch_is_reported(self):
        raw = _raw()
        # Swap the position fields of the first round's two rows: the plan no longer matches.
        first = [r for r in raw["rows"] if r["round"] == 0]
        first[0]["position"], first[1]["position"] = 1, 0
        report = build_report(raw)
        self.assertFalse(report["interleaving"]["paired"])
        self.assertTrue(report["interleaving"]["problems"])

    def test_private_values_never_reach_report(self):
        raw = _raw()
        raw["rows"][0]["sampling"]["host"]["private_key"] = "/Users/private/secret"
        raw["rows"][0]["stderr_tail"] = "secret command /home/private/x"
        report = build_report(raw)
        text = json.dumps(report)
        self.assertNotIn("PRIVATE", text)
        self.assertNotIn("root_rel", text)
        self.assertNotIn("stderr_tail", text)
        self.assertNotIn("private-root", text)
        self.assertNotIn("private_key", text)
        self.assertNotIn("someone", text)

    def test_report_text_refuses_private_path_and_address(self):
        with TemporaryDirectory() as temp:
            raw = _raw()
            raw["meta"]["co_tenant_note"] = "contact me at someone@gmail.com in /Users/alice/run"
            path = Path(temp) / "paired.json"
            path.write_text(json.dumps(raw))
            with self.assertRaisesRegex(ValueError, "leaks private data"):
                report_text(path)

    def test_memory_and_disk_sections_and_unknown_attribution(self):
        rows = []
        plan = schedule([("git", "layer")], 1, seed=1)
        for row_plan in plan:
            for position, arm in enumerate(row_plan["order"]):
                rows.append(_row(row_plan["pair"], 0, arm, position))
        report = build_report(_raw(rows, rounds=1))
        row = report["rows"][0]
        self.assertTrue(row["sampling"]["memory"]["measured"])
        self.assertEqual(row["sampling"]["memory"]["sampling_period_s"], 0.5)
        self.assertEqual(row["sampling"]["process_tree"]["sampling_period_s"], 1.0)
        self.assertIn("double-counts", row["sampling"]["process_tree"]["shared_page_risk"])
        self.assertEqual(row["disk"]["physical_attribution"], "known")
        self.assertIn("never add per-tree logical", row["disk"]["attribution_note"])
        broken = _row(plan[0]["pair"], 0, "git", 0, category="timeout")
        report2 = build_report(_raw([broken, rows[1]], rounds=1))
        self.assertEqual(report2["rows"][0]["sampling"]["status"], "not_measured")
        self.assertEqual(report2["rows"][0]["disk"]["physical_attribution"], "unknown")
        self.assertEqual(report2["failures"]["counts"]["timeout"], 1)
        self.assertEqual(report2["failures"]["counts"]["ok"], 1)

    def test_small_sample_gives_ranges_not_percentiles(self):
        report = build_report(_raw(rounds=2))
        aggregate = report["aggregates"]["git-vs-layer:git"]
        self.assertEqual(aggregate["rounds_ok"], 2)
        self.assertEqual(aggregate["prep_s"]["range"], [4.0, 4.0])
        self.assertIsNone(aggregate["prep_s"]["median"])
        self.assertFalse(report["interpretation"]["percentiles_computed"])
        self.assertIsNone(report["interpretation"]["significance_test"])
        enough = build_report(_raw(rounds=6))
        self.assertIsNotNone(enough["aggregates"]["git-vs-layer:git"]["prep_s"]["median"])

    def test_paired_difference_sign_follows_declared_definition(self):
        rows = []
        plan = schedule([("git", "layer")], 1, seed=5)
        order = plan[0]["order"]
        for position, arm in enumerate(order):
            # git total 11, layer total 9 -> git minus layer = +2 whichever ran second
            rows.append(_row(plan[0]["pair"], 0, arm, position, total=11.0 if arm == "git" else 9.0,
                             prep=5.0 if arm == "git" else 4.0, build=6.0 if arm == "git" else 5.0))
        report = build_report(_raw(rows, rounds=1))
        diff = report["paired_differences"]["git-vs-layer"]
        self.assertEqual(diff["per_round"][0]["total_s_diff"], 2.0)
        self.assertEqual(diff["per_round"][0]["prep_s_diff"], 1.0)
        self.assertTrue(diff["difference_definition"].startswith("git minus layer"))

    def test_failed_round_excluded_from_paired_difference(self):
        rows = []
        plan = schedule([("git", "layer")], 1, seed=5)
        for position, arm in enumerate(plan[0]["order"]):
            category = "ok" if arm == "git" else "import_failure"
            rows.append(_row(plan[0]["pair"], 0, arm, position, category=category))
        report = build_report(_raw(rows, rounds=1))
        self.assertEqual(report["paired_differences"], {})
        self.assertEqual(report["failures"]["counts"]["import_failure"], 1)
        self.assertEqual(report["failures"]["counts"]["ok"], 1)


if __name__ == "__main__":
    import unittest

    unittest.main()
