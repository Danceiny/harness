"""Leases: what the engineer starts, it gives back — and it never deletes outside what it may."""
from __future__ import annotations

import contextlib
import json
import os
import shutil
import signal
import subprocess
import time
from pathlib import Path
from unittest import mock

from tests import support
from harness import evidence, leases, lineage, paths, tasks, util


class DeletionAttempted(AssertionError):
    pass


@contextlib.contextmanager
def nothing_may_be_deleted():
    """Make every way of deleting a file fail loudly, so a wrong refusal cannot do harm."""
    def refuse(*args, **kwargs):
        raise DeletionAttempted("harness tried to delete %r" % (args,))

    with mock.patch("shutil.rmtree", refuse), mock.patch("pathlib.Path.unlink", refuse), \
            mock.patch("pathlib.Path.rmdir", refuse), mock.patch("os.unlink", refuse), \
            mock.patch("os.remove", refuse), mock.patch("os.rmdir", refuse):
        yield


def running(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:  # pragma: no cover
        return True
    state = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)], stdout=subprocess.PIPE,
                           stderr=subprocess.DEVNULL).stdout.decode("utf-8", "replace").strip()
    return bool(state) and not state.startswith("Z")


class LeaseTest(support.Sandbox):
    project = True

    def setUp(self):
        super().setUp()
        self.project = self.project_object()

    def tree(self, relative: str, size: int = 10) -> Path:
        """A directory with one file of ``size`` bytes, inside the workspace."""
        path = self.repo / relative
        path.mkdir(parents=True)
        (path / "data.bin").write_bytes(b"x" * size)
        return path

    def background_process(self) -> int:
        """A process the agent's shell started and left running (not a child of this test)."""
        proc = subprocess.run(["sh", "-c", "sleep 60 >/dev/null 2>&1 & echo $!"], stdout=subprocess.PIPE, check=True)
        pid = int(proc.stdout.decode("utf-8").strip())
        self.addCleanup(self._stop_if_still_our_sleep, pid)
        return pid

    @staticmethod
    def _stop_if_still_our_sleep(pid: int) -> None:
        command = subprocess.run(["ps", "-o", "command=", "-p", str(pid)], stdout=subprocess.PIPE,
                                 stderr=subprocess.DEVNULL).stdout.decode("utf-8", "replace")
        if "sleep 60" in command:
            with contextlib.suppress(OSError):
                os.kill(pid, signal.SIGKILL)

    def listed(self) -> list:
        return [lease["id"] for lease in leases.all_leases(self.project)]

    # --- registering -------------------------------------------------------------------------

    def test_a_path_lease_is_listed_with_an_absolute_path_and_described(self):
        self.tree("build/cache", size=10)
        with self.at("2026-01-01T00:00:00Z"):
            lease = leases.add(self.project, "path", "build/cache", ttl="2h", task="T-1", note="compiler cache")
        self.assertEqual(lease["ref"], str(self.repo / "build" / "cache"))
        self.assertEqual(lease["expires"], "2026-01-01T02:00:00Z")
        self.assertEqual(lease["project"], "demo")
        self.assertEqual(lease["engineer"], "ada-test")
        self.assertEqual(self.listed(), [lease["id"]])
        self.assertEqual(leases.get(lease["id"])["note"], "compiler cache")
        self.assertEqual([l["id"] for l in leases.all_leases(self.project, task="T-1")], [lease["id"]])
        self.assertEqual(leases.all_leases(self.project, task="T-2"), [])
        with self.at("2026-01-01T01:00:00Z"):
            info = leases.describe(lease)
        self.assertEqual(info, {"alive": True, "size": 10, "expired": False, "detail": "10 B"})

    def test_a_lease_without_a_ttl_lasts_eight_hours(self):
        self.tree("tmp-out")
        with self.at("2026-01-01T00:00:00Z"):
            lease = leases.add(self.project, "path", "tmp-out")
        self.assertEqual(lease["expires"], "2026-01-01T08:00:00Z")

    def test_on_linux_a_process_lease_needs_no_ps(self):
        """A slim container has no `ps`, and BusyBox's cannot print a start time: /proc tells both things."""
        root = self.tmp / "proc"
        nothing_on_path = self.tmp / "empty-bin"
        nothing_on_path.mkdir()

        def record(pid: int, state: str, started: int) -> None:
            (root / str(pid)).mkdir(parents=True, exist_ok=True)
            (root / str(pid) / "stat").write_text(
                "%d (dev server) %s 1 %s %d %s\n" % (pid, state, " ".join(["0"] * 17), started, " ".join(["0"] * 30)),
                encoding="utf-8")

        record(4321, "S", 777)
        with mock.patch.object(lineage, "PROC", str(root)), mock.patch.dict(os.environ, {"PATH": str(nothing_on_path)}):
            lease = leases.add(self.project, "process", "4321", task="T-1")
            self.assertEqual(lease["started"], "tick 777")
            self.assertEqual(leases.describe(lease)["detail"], "running")
            record(4321, "S", 999)
            self.assertFalse(leases.describe(lease)["alive"], "the number now belongs to a later process")
            self.assertEqual(leases._stop_process(lease), (True, "pid 4321 now belongs to another process; left alone"))
            record(4321, "Z", 777)
            self.assertFalse(leases.describe(lease)["alive"], "a zombie holds nothing")
            shutil.rmtree(str(root / "4321"))
            self.assertEqual(leases.describe(lease)["detail"], "gone")
            with self.assertRaises(util.HarnessError):
                leases.add(self.project, "process", "4321")

    def test_a_lease_that_cannot_hold_anything_is_refused(self):
        dead = subprocess.Popen(["true"])
        dead.wait()
        cases = [("socket", "x", ""), ("path", "  ", ""), ("process", "abc", ""), ("process", str(dead.pid), ""),
                 ("other", "db-snapshot", "")]
        for kind, ref, cleanup in cases:
            with self.subTest(kind=kind, ref=ref):
                with self.assertRaises(util.HarnessError):
                    leases.add(self.project, kind, ref, cleanup=cleanup)
        with self.assertRaises(util.HarnessError):
            leases.add(self.project, "path", "x", ttl="forever")
        self.assertEqual(self.listed(), [])

    def test_an_unknown_lease_is_refused(self):
        with self.assertRaises(util.HarnessError):
            leases.get("LS-20260101-000000")

    # --- what is due ---------------------------------------------------------------------------

    def test_an_expired_lease_is_due(self):
        self.tree("out")
        with self.at("2026-01-01T00:00:00Z"):
            lease = leases.add(self.project, "path", "out", ttl="1h")
        with self.at("2026-01-01T02:00:00Z"):
            due = leases.due(self.project)
        self.assertEqual([(entry[0]["id"], entry[2]) for entry in due], [(lease["id"], "expired 1h ago")])

    def test_a_lease_whose_thing_is_gone_is_due(self):
        path = self.tree("out")
        lease = leases.add(self.project, "path", "out")
        for child in path.iterdir():
            child.unlink()
        path.rmdir()
        self.assertEqual([(entry[0]["id"], entry[2]) for entry in leases.due(self.project)],
                         [(lease["id"], "already gone")])

    def test_a_lease_of_a_closed_task_is_due(self):
        task = tasks.create(self.project, "Add retry")
        self.tree("out")
        lease = leases.add(self.project, "path", "out", task=task["id"])
        self.assertEqual(leases.due(self.project), [])
        tasks.set_state(self.project, task, "cancelled", "not needed")
        self.assertEqual([(entry[0]["id"], entry[2]) for entry in leases.due(self.project)],
                         [(lease["id"], "task %s is closed" % task["id"])])

    def test_a_live_lease_of_an_open_task_is_not_due_until_asked_for(self):
        task = tasks.create(self.project, "Add retry")
        self.tree("out")
        lease = leases.add(self.project, "path", "out", task=task["id"])
        self.assertEqual(leases.due(self.project), [])
        self.assertEqual([(entry[0]["id"], entry[2]) for entry in leases.due(self.project, everything=True)],
                         [(lease["id"], "released on request")])
        self.assertEqual([(entry[0]["id"], entry[2]) for entry in leases.due(self.project, task=task["id"])],
                         [(lease["id"], "released on request")])

    def test_a_task_holds_only_leases_whose_thing_still_exists(self):
        self.tree("kept")
        gone = self.tree("gone")
        kept = leases.add(self.project, "path", "kept", task="T-1")
        lost = leases.add(self.project, "path", "gone", task="T-1")
        for child in gone.iterdir():
            child.unlink()
        gone.rmdir()
        self.assertEqual([lease["id"] for lease in leases.held_for(self.project, "T-1")], [kept["id"]])
        leases.forget_gone(self.project, "T-1")
        self.assertEqual(self.listed(), [kept["id"]])
        self.assertNotIn(lost["id"], self.listed())

    # --- giving paths back ----------------------------------------------------------------------

    def test_releasing_a_path_inside_the_workspace_removes_it(self):
        path = self.tree("build/cache", size=2048)
        lease = leases.add(self.project, "path", "build/cache")
        ok, message, freed = leases.release(lease["id"])
        self.assertTrue(ok, message)
        self.assertEqual(freed, 2048)
        self.assertEqual(message, "removed (2.0 KB)")
        self.assertFalse(path.exists())
        self.assertTrue((self.repo / "build").is_dir())
        self.assertEqual(self.listed(), [])

    def test_releasing_a_path_in_the_harness_home_or_a_temp_directory_removes_it(self):
        for path in (paths.home() / "scratch" / "run-1", self.tmp / "scratch-dir"):
            with self.subTest(path=path):
                path.mkdir(parents=True)
                (path / "f").write_text("x", encoding="utf-8")
                lease = leases.add(self.project, "path", str(path))
                ok, message, _freed = leases.release(lease["id"])
                self.assertTrue(ok, message)
                self.assertFalse(path.exists())

    def test_releasing_a_path_that_is_already_gone_succeeds(self):
        self.tree("out")
        lease = leases.add(self.project, "path", "out")
        (self.repo / "out" / "data.bin").unlink()
        (self.repo / "out").rmdir()
        self.assertEqual(leases.release(lease["id"]), (True, "already gone", 0))
        self.assertEqual(self.listed(), [])

    def assertRefused(self, ref: str, why: str) -> None:
        lease = leases.add(self.project, "path", ref)
        with nothing_may_be_deleted():
            ok, message, freed = leases.release(lease["id"])
        self.assertFalse(ok, message)
        self.assertEqual(freed, 0)
        self.assertIn("not deleted: " + why, message)
        self.assertTrue(Path(ref).exists())
        self.assertIn(lease["id"], self.listed(), "a refused lease must stay on the books")

    def test_a_directory_outside_the_workspace_home_and_temp_directories_is_refused(self):
        outside = "/usr/bin"  # exists everywhere; nothing can be deleted while this test runs
        self.assertTrue(os.path.isdir(outside))
        self.assertRefused(outside, "it is outside the workspace, the harness home and the temp directories")

    def test_a_root_like_path_is_refused(self):
        self.assertRefused("/usr", "it is a root directory")

    def test_the_home_directory_itself_is_refused(self):
        self.assertRefused(str(Path.home()), "it is a root directory")

    def test_the_workspace_itself_is_refused(self):
        self.assertRefused(str(self.repo), "it is a root directory")

    def test_the_harness_home_itself_is_refused(self):
        self.assertRefused(str(paths.home()), "it is a root directory")

    def test_releasing_a_symlink_removes_the_link_and_never_what_it_points_to(self):
        precious = self.tmp / "precious"
        precious.mkdir()
        (precious / "keep.txt").write_text("keep me", encoding="utf-8")
        link = self.repo / "link-to-precious"
        link.symlink_to(precious, target_is_directory=True)
        lease = leases.add(self.project, "path", "link-to-precious")
        ok, message, _freed = leases.release(lease["id"])
        self.assertTrue(ok, message)
        self.assertFalse(link.is_symlink() or link.exists())
        self.assertEqual((precious / "keep.txt").read_text(encoding="utf-8"), "keep me")

    # --- processes ----------------------------------------------------------------------------

    def test_a_process_lease_is_described_as_running(self):
        pid = self.background_process()
        lease = leases.add(self.project, "process", str(pid))
        self.assertTrue(lease["started"])
        info = leases.describe(lease)
        self.assertTrue(info["alive"])
        self.assertEqual(info["detail"], "running")

    def test_releasing_a_process_stops_it(self):
        pid = self.background_process()
        lease = leases.add(self.project, "process", str(pid))
        started = time.monotonic()
        ok, message, _freed = leases.release(lease["id"])
        self.assertTrue(ok, message)
        self.assertEqual(message, "stopped")
        self.assertLess(time.monotonic() - started, 5)
        deadline = time.monotonic() + 2
        while running(pid) and time.monotonic() < deadline:
            time.sleep(0.05)
        self.assertFalse(running(pid))
        self.assertEqual(self.listed(), [])

    def test_a_reused_pid_is_left_alone(self):
        pid = self.background_process()
        lease = leases.add(self.project, "process", str(pid))
        # Make the record describe a different process that once had this pid.
        records = json.loads(paths.leases_file().read_text(encoding="utf-8"))
        records[lease["id"]]["started"] = "Thu Jan  1 00:00:00 1970"
        paths.leases_file().write_text(json.dumps(records), encoding="utf-8")
        self.assertFalse(leases.describe(leases.get(lease["id"]))["alive"])
        ok, message, _freed = leases.release(lease["id"])
        self.assertTrue(ok, message)
        self.assertIn("now belongs to another process; left alone", message)
        self.assertTrue(running(pid))

    # --- cleanup commands -----------------------------------------------------------------------

    def test_an_other_lease_is_given_back_by_its_cleanup_command(self):
        self.write("marker.txt", "held\n")
        lease = leases.add(self.project, "other", "seed-db", cleanup="rm marker.txt", task="T-1")
        ok, message, _freed = leases.release(lease["id"])
        self.assertTrue(ok, message)
        self.assertRegex(message, r"^cleanup `rm marker.txt` ran \(E-\d{8}-[0-9a-f]{6}\)$")
        self.assertFalse((self.repo / "marker.txt").exists())
        self.assertEqual(self.listed(), [])
        recorded = evidence.entries(self.project)[-1]
        self.assertEqual((recorded["label"], recorded["task"], recorded["exit_code"]), ("lease-cleanup", "T-1", 0))

    def test_a_failing_cleanup_command_keeps_the_lease(self):
        lease = leases.add(self.project, "other", "seed-db", cleanup="exit 3")
        ok, message, _freed = leases.release(lease["id"])
        self.assertFalse(ok)
        self.assertIn("failed", message)
        self.assertEqual(self.listed(), [lease["id"]])

    def test_a_cleanup_command_replaces_the_built_in_way_of_giving_back(self):
        path = self.tree("served")
        lease = leases.add(self.project, "path", "served", cleanup="true")
        ok, message, _freed = leases.release(lease["id"])
        self.assertTrue(ok, message)
        self.assertTrue(path.is_dir(), "the cleanup command, not harness, decides what happens to the path")
        self.assertEqual(self.listed(), [])


if __name__ == "__main__":
    import unittest

    unittest.main()
