import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

import crash
from crash import (
    _result_kind,
    child_probe,
    interpret_facts,
    parse_list_names,
    parse_mount_table,
    parse_probe,
    parse_read_text,
    probe_list,
    probe_read,
    probe_write,
    sanitize_problems,
    sanitized,
)


class MountTableTest(unittest.TestCase):
    def test_parse_mount_table_matches_exact_path_only(self):
        text = (
            "127.0.0.1:/ on /private/tmp/x/mnt/b1 (nfs, nodev, nosuid)\n"
            "layerfs on /private/tmp/x/mnt/b2 type fuse (rw,nosuid)\n"
            "127.0.0.1:/ on /private/tmp/x/mnt/b3 (nfs, nodev, nosuid)\n"
        )
        self.assertTrue(parse_mount_table(text, "/private/tmp/x/mnt/b1"))
        self.assertTrue(parse_mount_table(text, "/private/tmp/x/mnt/b2"))
        self.assertTrue(parse_mount_table(text, "/tmp/x/mnt/b3"))
        self.assertFalse(parse_mount_table(text, "/private/tmp/x/mnt/b1/sub"))
        self.assertFalse(parse_mount_table(text, "/private/tmp/x/mnt/b4"))
        nested = text + "layerfs on /private/tmp/x/mnt/b2/inner type fuse (rw)\n"
        self.assertTrue(parse_mount_table(nested, "/private/tmp/x/mnt/b2/inner"))
        self.assertTrue(parse_mount_table(nested, "/private/tmp/x/mnt/b2"))
        self.assertFalse(parse_mount_table("", "/tmp/x"))

    def test_parse_mount_table_ignores_realpath_alias_of_other_mount(self):
        text = "layerfs on /private/tmp/x/mnt/b1 type fuse (rw)\n"
        # /tmp and /private/tmp resolve to the same directory on macOS; no mount line is invented.
        self.assertTrue(parse_mount_table(text, "/private/tmp/x/mnt/b1"))
        self.assertFalse(parse_mount_table(text, "/private/tmp/x/mnt/b1/sub"))


class InterpretFactsTest(unittest.TestCase):
    ENTRY = {"workspace": "host:b1", "project": "s/h", "branch": "b1", "path": "/tmp/p/b1"}

    def test_ok_answers_build_confirmed_facts(self):
        facts = interpret_facts(
            self.ENTRY, mount_present=True, list_kind="ok",
            list_data={"items": [{"workspace": "host:b2"}, {"workspace": "host:b1", "project": "s/h"},
                                 {"workspace": "host:b1", "project": "s/h", "branch": "other"}]},
            head_kind="ok", head_data={"commit": "abc"}, status_kind="ok",
            status_data={"changes": [{"path": "/tail.txt", "change": "added"}], "commit": "abc"},
            status_elapsed_s=0.1,
        )
        self.assertTrue(facts["mount_present"])
        self.assertEqual(facts["listed"]["workspace"], "host:b1")
        self.assertEqual(facts["listed"]["project"], "s/h")
        self.assertEqual(facts["head"], "abc")
        self.assertEqual(facts["status"], "ok")
        self.assertEqual(len(facts["status_changes"]), 1)

    def test_refusals_and_timeouts_become_unknown(self):
        facts = interpret_facts(
            self.ENTRY, mount_present=True, list_kind="refused:Busy", list_data={"items": []},
            head_kind="ok", head_data={"commit": "abc"}, status_kind="timeout", status_data=None,
        )
        self.assertIsNone(facts["listed"])
        self.assertEqual(facts["status"], "timeout")
        self.assertIsNone(facts["status_changes"])
        from ownership import cross_check
        verdict = cross_check({**self.ENTRY, "task": "T-1", "owner": "o"}, facts)
        self.assertEqual(verdict["verdict"], "unknown")
        self.assertTrue(any("no row" in p for p in verdict["problems"]))
        self.assertTrue(any("workspace status" in p for p in verdict["problems"]))

    def test_result_kind_classifies_json_answers(self):
        self.assertEqual(_result_kind({"code": 0, "out": '{"ok":true}', "err": "", "timed_out": False})[0], "ok")
        self.assertEqual(_result_kind({"code": 0, "out": "text", "err": "", "timed_out": False})[0], "unparsed")
        kind, data = _result_kind({"code": 125, "out": "", "err": '{"error":"Busy","message":"x"}', "timed_out": False})
        self.assertEqual(kind, "refused:Busy")
        self.assertEqual(data["message"], "x")
        self.assertEqual(_result_kind({"code": None, "out": "", "err": "", "timed_out": True})[0], "timeout")
        self.assertEqual(_result_kind({"code": 2, "out": "", "err": "boom", "timed_out": False})[0], "failed:2")


class ChildProbeTest(unittest.TestCase):
    def test_blocked_child_is_killed_at_timeout_and_reaped(self):
        began = time.monotonic()
        probe = child_probe("import time; time.sleep(30)", [], timeout=0.4)
        took = time.monotonic() - began
        self.assertEqual(probe["state"], "blocked")
        self.assertTrue(probe["timed_out"])
        self.assertTrue(probe["killed_at_timeout"])
        self.assertTrue(probe["reaped"])
        self.assertIsNotNone(probe["exit_code"])
        self.assertLess(took, 15.0)
        self.assertLess(probe["elapsed_s"], 15.0)

    def test_failing_child_reports_error_class(self):
        # A generous timeout: under load a Python child may take seconds just to start.
        probe = child_probe(
            "import sys; print('ERR MemoryError 12'); sys.exit(3)", [], timeout=60.0)
        self.assertEqual(probe["state"], "failed")
        self.assertFalse(probe["timed_out"])
        self.assertEqual(parse_probe(probe)["error_class"], "MemoryError")

    def test_probes_roundtrip_on_a_plain_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            write = probe_write(path / "f.txt", "hello", 60.0)
            self.assertEqual(write["state"], "ok")
            read = probe_read(path / "f.txt", 60.0)
            self.assertEqual(parse_read_text(read), "hello")
            listed = probe_list(path, 60.0)
            self.assertEqual(parse_list_names(listed), ["f.txt"])
            self.assertEqual(parse_probe(listed)["count"], 1)
            self.assertEqual(parse_probe(listed)["state"], "ok")
            missing = parse_probe(probe_read(path / "missing", 60.0))
            self.assertEqual(missing["state"], "failed")
            self.assertEqual(missing["error_class"], "FileNotFoundError")


class SanitizeTest(unittest.TestCase):
    def sample(self):
        return {
            "platform": "Darwin",
            "nested": {"status": "refused:Busy", "elapsed": 2.0},
            "rows": [{"rel": "/tail.txt", "kind": "uncommitted_write"}],
            "probes": [{"state": "blocked", "killed_at_timeout": True}],
            "errors": [],
        }

    def test_clean_record_has_no_forbidden_tokens(self):
        self.assertEqual(sanitize_problems(self.sample(), ["/private/tmp/x", "my-host"]), [])
        root = tempfile.mkdtemp(prefix="crash-safe-")
        self.addCleanup(shutil.rmtree, root, True)
        self.assertEqual(sanitized(self.sample(), root)["platform"], "Darwin")

    def test_forbidden_tokens_commit_ids_paths_and_addresses_are_reported(self):
        for bad, needle in [
            ({**self.sample(), "root": "/private/tmp/abc/mnt"}, "forbidden"),
            ({**self.sample(), "head": "121e5767ee7ffb2ff20e0c2276571f607359e9aa78"}, "hex"),
            ({**self.sample(), "who": "someone@example.com"}, "address"),
            ({**self.sample(), "path": "x /Users/pat/y"}, "absolute"),
            ({**self.sample(), "path": "/home/pat/y"}, "absolute"),
        ]:
            problems = sanitize_problems(bad, ["/private/tmp/abc"])
            self.assertTrue(any(needle in p for p in problems), (bad, problems))
        clean = self.sample()
        clean["rel"] = "/tail.txt"
        saved = crash.sanitized(clean, "/private/tmp/not-in-record")
        self.assertEqual(saved["rel"], "/tail.txt")

    def test_sanitized_raises_on_leak(self):
        with tempfile.TemporaryDirectory() as tmp:
            bad = {"path": tmp}
            with self.assertRaisesRegex(RuntimeError, "not sanitized"):
                sanitized(bad, tmp)


class RealLayerFSTest(unittest.TestCase):
    """Runs the full scenario against a real LayerFS 2.0.1 binary when one is given.

    Set LAYERFS_CRASH_REAL=1 and point LAYERFS_BIN at the directory holding
    `layerfs` (and `layerfs-daemon` beside it, as the release ships them) to
    exercise freeze, exit, recovery and lease renewal.  Skipped otherwise.
    """

    def test_real_scenario(self):
        if os.environ.get("LAYERFS_CRASH_REAL") != "1":
            self.skipTest("set LAYERFS_CRASH_REAL=1 and LAYERFS_BIN to run the real host-mount scenario")
        bins = Path(os.environ.get("LAYERFS_BIN", "/tmp/lf-bin"))
        if not (bins / "layerfs").exists() or not (bins / "layerfs-daemon").exists():
            self.skipTest(f"LayerFS 2.0.1 binaries not found under {bins}")
        with tempfile.TemporaryDirectory(prefix="crash-real-") as tmp:
            root = Path(tmp) / "r"
            result, probes = crash.run_scenario(root, bins, timeout=2.0, lease_ttl=20, short_ttl=2)
            result = sanitized(result, root, bins)
            self.assertEqual(result["layerfs_version"], "layerfs 2.0.1")
            self.assertTrue(all(v["verdict"] == "confirmed" for v in result["confirm"].values()), result["confirm"])
            self.assertTrue(result["lease_renewal"]["due_when_renewed"])
            self.assertTrue(result["lease_renewal"]["siblings_unmodified"])
            self.assertTrue(result["lease_renewal"]["renewals"] >= 1)
            self.assertTrue(result["lease_renewal"]["sibling_isolation_after_renew"]["b1"]["foreign_absent"])
            self.assertTrue(result["leases_before_fault"]["clean_expired_released"])
            self.assertFalse(result["leases_before_fault"]["dirty_expired_released"])
            self.assertTrue(result["leases_before_fault"]["dirty_workspace_still_listed"])
            lost = result["backend_lost"]
            self.assertFalse(lost["write_allowed"])
            self.assertEqual(lost["ownership_verdict"], "unknown")
            self.assertFalse(lost["cleanup_released"])
            self.assertTrue(lost["cleanup_kept"])
            self.assertTrue(all(lost["durable_readable_from_store"].values()))
            self.assertTrue(lost["mount_probes_blocked_and_killed"])
            self.assertTrue(lost["write_probe_w1"]["killed_at_timeout"] or lost["write_probe_w1"]["state"] == "blocked")
            self.assertEqual(lost["recursive_mount_scans"], 0)
            self.assertGreaterEqual(result["probes_blocked_at_timeout"], 4)
            self.assertTrue(result["probes_blocked_no_recurse"])
            self.assertTrue(result["after_freeze_lifted"]["ownership_verdict"] == "confirmed")
            self.assertTrue(result["after_freeze_lifted"]["pending_tail_still_present"])
            dead = result["backend_exit"]
            self.assertFalse(dead["write_allowed"])
            self.assertEqual(dead["ownership_verdict"], "unknown")
            self.assertFalse(dead["cleanup_released"])
            self.assertTrue(all(dead["durable_readable_from_store"].values()))
            b1, b2 = result["recovery"]["b1"], result["recovery"]["b2"]
            self.assertEqual(b1["durable_verified"], ["/c1.txt"])
            self.assertEqual(b1["pending_recovered"], [])
            self.assertEqual([(u["path"], u["kind"]) for u in b1["unrecoverable"]],
                             [("/tail.txt", "uncommitted_write")])
            # Stale local leftovers under a mountpoint are platform/timing dependent;
            # when any exist they must be listed and preserved, never silently deleted.
            if b1["stale_untrusted_files"]:
                self.assertTrue(b1["stale_preserved"])
                for name in b1["stale_untrusted_files"]:
                    self.assertNotIn(name, b1["recovered_listing"])
            self.assertEqual(b1["remount_verdict"], "confirmed")
            self.assertEqual(b2["durable_verified"], ["/c2.txt"])
            self.assertEqual([(u["path"], u["kind"]) for u in b2["unrecoverable"]],
                             [("/tail2.txt", "uncommitted_write")])
            self.assertTrue(b2["foreign_files_absent"])
            after = result["leases_after_recovery"]
            self.assertTrue(after["cross_task_release_refused"])
            self.assertTrue(after["own_release_b1"], after)
            self.assertTrue(after["own_release_b2"], after)
            self.assertTrue(all(p.get("error_class") in (None, "FileNotFoundError") for p in probes
                                if p.get("state") == "failed"), probes)


if __name__ == "__main__":
    unittest.main()
