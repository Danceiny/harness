import os
from pathlib import Path
import tempfile
import unittest

from measure import (
    disk_delta,
    disk_snapshot,
    host_pressure_sample,
    parse_meminfo,
    parse_memory_pressure,
    parse_ps,
    parse_swapusage,
    parse_vm_stat,
    process_tree,
    tree_snapshot,
)


PS_SAMPLE = """\
    1     0   0.0   6368 /sbin/launchd
  200   1   25.0  102400 node /tmp/private-root/x/node_modules/.bin/vite build
  201   200  50.0  204800 node /tmp/private-root/x/vite-worker
  300     1   0.0   30640 /opt/layerfs-daemon --config /tmp/private-root/x/lr/daemon.setup
  400     1   40.0  512000 /Applications/Other.app/Other Helper
"""

VM_SAMPLE = """\
Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                                     4872.
Pages active:                                 456378.
Pages wired down:                             493282.
Pages occupied by compressor:                 641220.
"""

MEMINFO_SAMPLE = """\
MemTotal:        8131772 kB
MemFree:          380732 kB
MemAvailable:     5848692 kB
SwapTotal:             0 kB
SwapFree:              0 kB
"""


class MeasureParseTest(unittest.TestCase):
    def test_parse_ps_and_tree_membership(self):
        rows = parse_ps(PS_SAMPLE)
        self.assertEqual(len(rows), 5)
        self.assertEqual(rows[1]["rss_kb"], 102400)
        picked = process_tree(rows, [200], markers=("/tmp/private-root/x",))
        pids = sorted(row["pid"] for row in picked["rows"])
        # Root 200, its child 201, and the detached daemon 300 matched by the scratch marker;
        # the unrelated host process 400 stays out.
        self.assertEqual(pids, [200, 201, 300])
        self.assertEqual(picked["detached_pids"], [300])

    def test_parse_os_counters(self):
        vm = parse_vm_stat(VM_SAMPLE)
        self.assertEqual(vm["page_size"], 16384)
        self.assertEqual(vm["bytes"]["pages_free"], 4872 * 16384)
        self.assertEqual(parse_memory_pressure("System-wide memory free percentage: 29%\n"), 29.0)
        self.assertIsNone(parse_memory_pressure("no such line"))
        swap = parse_swapusage("total = 27648.00M  used = 26200.94M  free = 1447.06M  (encrypted)")
        self.assertEqual(swap["total_bytes"], int(27648 * 1024 * 1024))
        self.assertEqual(swap["used_bytes"], int(26200.94 * 1024 * 1024))
        info = parse_meminfo(MEMINFO_SAMPLE)
        self.assertEqual(info["MemAvailable"], 5848692 * 1024)
        self.assertEqual(info["MemTotal"], 8131772 * 1024)

    def test_host_pressure_sample_is_marked_measured_or_not(self):
        sample = host_pressure_sample()
        self.assertIn("measured", sample)
        if sample["measured"]:
            self.assertIsInstance(sample["free_pct"], float)
        else:
            self.assertIn("reason", sample)

    def test_tree_snapshot_marks_measured(self):
        snap = tree_snapshot([os.getpid()], markers=())
        self.assertTrue(snap["measured"])
        self.assertGreaterEqual(snap["processes"], 1)
        self.assertIsInstance(snap["rss_bytes"], int)

    def test_disk_snapshot_skips_mount_points_and_excluded_subtrees(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "arm").mkdir()
            (root / "arm" / "keep.txt").write_bytes(b"a" * 100)
            (root / "arm" / "store").mkdir()
            (root / "arm" / "store" / "blob").write_bytes(b"b" * 5000)
            snap = disk_snapshot(
                {"arm": root / "arm", "store": root / "arm" / "store"},
                str(root),
                exclude=(root / "arm" / "store",),
            )
            self.assertEqual(snap["trees"]["arm"]["logical_bytes"], 100)
            self.assertEqual(snap["trees"]["store"]["logical_bytes"], 5000)
            self.assertEqual(snap["trees"]["arm"]["skipped_mounts"], 0)


class DiskTest(unittest.TestCase):
    def test_walk_counts_logical_and_allocated(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "dir").mkdir()
            (root / "dir" / "a.txt").write_bytes(b"x" * 5000)
            (root / "link").symlink_to(root / "dir/a.txt")
            snap = disk_snapshot({"arm": root}, str(root))
            tree = snap["trees"]["arm"]
            self.assertTrue(tree["measured"])
            self.assertEqual(tree["logical_bytes"], 5000)
            self.assertEqual(tree["files"], 1)
            self.assertEqual(tree["symlinks"], 1)
            self.assertGreaterEqual(tree["allocated_bytes"], 5000)
            self.assertIn("free_bytes", snap["fs"])

    def test_delta_reports_baseline_and_keeps_physical_attribution_honest(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "arm"
            before = disk_snapshot({"arm": root}, str(root.parent))
            root.mkdir()
            (root / "new.txt").write_bytes(b"y" * 10000)
            after = disk_snapshot({"arm": root}, str(root.parent))
            delta = disk_delta(before, after)
            tree = delta["trees"]["arm"]
            self.assertEqual(tree["before_logical_bytes"], 0)
            self.assertEqual(tree["after_logical_bytes"], 10000)
            self.assertEqual(tree["logical_delta_bytes"], 10000)
            self.assertEqual(delta["logical_growth_bytes"], 10000)
            self.assertEqual(delta["allocated_growth_bytes"], tree["allocated_delta_bytes"])
            # A shared host filesystem keeps physical attribution unknown by default.
            self.assertEqual(delta["physical_attribution"], "unknown")
            self.assertFalse(delta["isolated_volume"])
            self.assertIsNotNone(delta["whole_fs_free_space_change_bytes"])
            self.assertIsNotNone(delta["baseline"]["fs_free_bytes"])
            self.assertIsNotNone(delta["after"]["fs_free_bytes"])
            self.assertIn("never add per-tree logical", delta["attribution_note"].lower())
            # Only an explicitly isolated volume lets the caller claim known attribution.
            isolated = disk_delta(before, after, isolated_volume=True)
            self.assertEqual(isolated["physical_attribution"], "known")
            self.assertTrue(isolated["isolated_volume"])

    def test_attribution_unknown_when_delta_unmeasurable(self):
        delta = disk_delta({"fs": {"measured": False, "reason": "X"}, "trees": {}}, {"fs": {}, "trees": {}})
        self.assertEqual(delta["physical_attribution"], "unknown")
        self.assertIsNone(delta["whole_fs_free_space_change_bytes"])
        self.assertIsNotNone(delta["attribution_reason"])
        self.assertEqual(delta["trees"], {})


if __name__ == "__main__":
    unittest.main()
