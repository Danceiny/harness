"""Verification evidence: every run is kept with its command, exit code, output and commit."""
from __future__ import annotations

import os
import subprocess
import time
from pathlib import Path

from tests import support
from harness import config, evidence, paths, util


def alive(pid: int) -> bool:
    """True while the process exists and is not a zombie."""
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:  # pragma: no cover - someone else's process: it exists
        return True
    state = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)], stdout=subprocess.PIPE,
                           stderr=subprocess.DEVNULL).stdout.decode("utf-8", "replace").strip()
    return bool(state) and not state.startswith("Z")


class RunTest(support.Sandbox):
    project = True

    def setUp(self):
        super().setUp()
        self.project = self.project_object()

    def log(self, meta: dict) -> str:
        return (Path(meta["path"]) / "output.log").read_text(encoding="utf-8")

    def test_a_run_keeps_command_exit_code_output_and_commit(self):
        command = "echo out; echo err >&2; exit 3"
        meta = evidence.run_recorded(self.project, command, label="unit", task_id="T-1")
        self.assertEqual(meta["command"], command)
        self.assertEqual(meta["exit_code"], 3)
        self.assertFalse(meta["timed_out"])
        self.assertEqual(meta["head"], self.git("rev-parse", "HEAD"))
        self.assertEqual(meta["branch"], "main")
        self.assertEqual(meta["label"], "unit")
        self.assertEqual(meta["task"], "T-1")
        self.assertEqual(meta["engineer"], "ada-test")
        self.assertEqual(self.log(meta), "out\nerr\n")
        self.assertEqual(meta["tail"], "out\nerr")
        self.assertRegex(meta["id"], r"^E-\d{8}-[0-9a-f]{6}$")

    def test_the_record_survives_on_disk(self):
        meta = evidence.run_recorded(self.project, "echo kept")
        loaded = evidence.load(self.project, meta["id"])
        for key in ("id", "command", "exit_code", "head", "started", "duration_s", "dirty", "cwd"):
            self.assertEqual(loaded[key], meta[key], key)
        self.assertEqual(loaded["path"], meta["path"])
        self.assertTrue(Path(meta["path"]).is_relative_to(paths.home() / "evidence" / "demo"))

    def test_an_unknown_evidence_id_is_refused(self):
        with self.assertRaises(util.HarnessError):
            evidence.load(self.project, "E-20260101-000000")

    def test_an_argv_command_is_recorded_shell_quoted(self):
        meta = evidence.run_recorded(self.project, ["printf", "%s|", "two words", "it's"])
        self.assertEqual(meta["command"], "printf '%s|' 'two words' 'it'\"'\"'s'")
        self.assertEqual(self.log(meta), "two words|it's|")

    def test_a_command_runs_in_the_workspace_unless_told_otherwise(self):
        here = evidence.run_recorded(self.project, "pwd")
        self.assertEqual(Path(self.log(here).strip()).resolve(), self.repo.resolve())
        self.assertEqual(here["cwd"], ".")
        (self.repo / "sub").mkdir()
        there = evidence.run_recorded(self.project, "pwd", cwd=self.repo / "sub")
        self.assertEqual(Path(self.log(there).strip()).resolve(), (self.repo / "sub").resolve())
        self.assertEqual(there["cwd"], "sub")

    def test_a_command_that_reads_stdin_gets_end_of_file_instead_of_hanging(self):
        started = time.monotonic()
        meta = evidence.run_recorded(self.project, "cat; echo after", timeout=20)
        self.assertLess(time.monotonic() - started, 10)
        self.assertEqual(meta["exit_code"], 0)
        self.assertEqual(self.log(meta), "after\n")

    def test_a_command_that_cannot_start_is_recorded_as_exit_127(self):
        meta = evidence.run_recorded(self.project, ["no-such-program-for-harness-tests"])
        self.assertEqual(meta["exit_code"], 127)
        self.assertIn("harness: cannot start", self.log(meta))
        self.assertEqual(evidence.entries(self.project)[-1]["exit_code"], 127)

    def test_a_timeout_kills_the_whole_process_group_and_is_reported(self):
        pid_file = self.tmp / "grandchild.pid"
        started = time.monotonic()
        meta = evidence.run_recorded(
            self.project, "sleep 30 & echo $! > '%s'; echo started; wait" % pid_file, timeout=0.5)
        self.assertLess(time.monotonic() - started, 10)
        self.assertTrue(meta["timed_out"])
        self.assertEqual(meta["exit_code"], 124)
        self.assertIn("started", self.log(meta))
        self.assertIn("harness: timed out; the process group was terminated", self.log(meta))
        self.assertIn(" TIMEOUT ", evidence.receipt(meta))
        grandchild = int(pid_file.read_text(encoding="utf-8").strip())
        deadline = time.monotonic() + 3
        while alive(grandchild) and time.monotonic() < deadline:
            time.sleep(0.05)
        self.assertFalse(alive(grandchild), "the background child outlived the timeout")

    def test_artifacts_are_copied_into_the_evidence(self):
        self.write("report.html", "<h1>ok</h1>\n")
        self.write("screens/home.png", "png-bytes")
        meta = evidence.run_recorded(self.project, "true", artifacts=["report.html", "screens", "missing.png"])
        self.assertEqual(meta["artifacts"], ["report.html", "screens"])
        kept = Path(meta["path"]) / "artifacts"
        self.assertEqual((kept / "report.html").read_text(encoding="utf-8"), "<h1>ok</h1>\n")
        self.assertEqual((kept / "screens" / "home.png").read_text(encoding="utf-8"), "png-bytes")
        self.assertFalse((kept / "missing.png").exists())

    def test_an_artifact_outlives_the_file_it_was_copied_from(self):
        self.write("report.html", "first\n")
        meta = evidence.run_recorded(self.project, "true", artifacts=[str(self.repo / "report.html")])
        self.write("report.html", "overwritten\n")
        self.assertEqual((Path(meta["path"]) / "artifacts" / "report.html").read_text(encoding="utf-8"), "first\n")
        self.assertEqual(evidence.load(self.project, meta["id"])["artifacts"], ["report.html"])

    def test_entries_lists_the_runs_filtered_by_task_and_limited_to_the_latest(self):
        first = evidence.run_recorded(self.project, "echo 1", task_id="T-1")
        evidence.run_recorded(self.project, "echo 2", task_id="T-2")
        third = evidence.run_recorded(self.project, "echo 3", task_id="T-1")
        self.assertEqual([e["id"] for e in evidence.entries(self.project, task_id="T-1")], [first["id"], third["id"]])
        self.assertEqual([e["command"] for e in evidence.entries(self.project, limit=2)], ["echo 2", "echo 3"])
        self.assertEqual(len(evidence.entries(self.project, limit=0)), 3)
        self.assertEqual(evidence.entries(self.project, task_id="T-9"), [])

    def test_the_receipt_states_the_verdict_duration_commit_and_command(self):
        passed = evidence.run_recorded(self.project, "true")
        failed = evidence.run_recorded(self.project, "exit 3")
        head = self.git("rev-parse", "HEAD")[:10]
        self.assertRegex(evidence.receipt(passed), r"^%s PASS \d+\.\ds @%s  true$" % (passed["id"], head))
        self.assertRegex(evidence.receipt(failed), r"^%s FAIL\(3\) \d+\.\ds @%s  exit 3$" % (failed["id"], head))

    def test_the_receipt_marks_a_tree_with_uncommitted_changes(self):
        self.write("wip.txt", "not committed\n")
        meta = evidence.run_recorded(self.project, "true")
        self.assertTrue(meta["dirty"])
        self.assertIn("+dirty", evidence.receipt(meta))

    def test_the_evidence_store_is_private_to_this_user(self):
        meta = evidence.run_recorded(self.project, "echo secret-ish")
        store = paths.home() / "evidence" / "demo"
        self.assertEqual(store.stat().st_mode & 0o777, 0o700)
        self.assertEqual(Path(meta["path"]).stat().st_mode & 0o777, 0o700)
        self.assertEqual((Path(meta["path"]) / "meta.json").stat().st_mode & 0o777, 0o600)


class RetentionTest(support.Sandbox):
    project = True

    def setUp(self):
        super().setUp()
        self.project = self.project_object()
        with self.at("2026-01-10T12:00:00Z"):
            self.old = evidence.run_recorded(self.project, "echo old")
        with self.at("2026-04-20T12:00:00Z"):
            self.new = evidence.run_recorded(self.project, "echo new")

    def days(self, **kwargs) -> list:
        return [day.name for day, _size in evidence.expired(**kwargs)]

    def retain(self, days) -> None:
        config.set_value(paths.engineer_config(), "retention", "evidence_days", days)

    def test_days_older_than_the_default_ninety_are_expired(self):
        with self.at("2026-04-25T00:00:00Z"):
            self.assertEqual(self.days(), ["2026-01-10"])
        with self.at("2026-04-08T00:00:00Z"):  # 88 days after the old run
            self.assertEqual(self.days(), [])

    def test_a_longer_retention_period_keeps_them(self):
        self.retain(365)
        with self.at("2026-04-25T00:00:00Z"):
            self.assertEqual(self.days(), [])
        with self.at("2027-01-20T00:00:00Z"):
            self.assertEqual(self.days(), ["2026-01-10"])

    def test_retention_never_drops_below_the_ninety_day_floor(self):
        self.assertEqual(config.EVIDENCE_FLOOR_DAYS, 90)
        self.retain(30)
        with self.at("2026-03-01T00:00:00Z"):  # 50 days after the old run
            self.assertEqual(self.days(), [])
        with self.at("2026-04-25T00:00:00Z"):
            self.assertEqual(self.days(), ["2026-01-10"])

    def test_expired_reports_the_size_of_each_day(self):
        with self.at("2026-04-25T00:00:00Z"):
            (day, size), = evidence.expired()
        self.assertEqual(size, util.dir_size(day))
        self.assertGreater(size, 0)

    def test_expired_can_be_limited_to_one_project(self):
        other = paths.home() / "evidence" / "someone-else" / "2026-01-01"
        other.mkdir(parents=True)
        (other / "x").write_text("x", encoding="utf-8")
        with self.at("2026-04-25T00:00:00Z"):
            self.assertEqual(self.days(), ["2026-01-10", "2026-01-01"])
            self.assertEqual(self.days(project_id="demo"), ["2026-01-10"])
            self.assertEqual(self.days(project_id="someone-else"), ["2026-01-01"])

    def test_purge_removes_only_expired_days_and_their_index_lines(self):
        with self.at("2026-04-25T00:00:00Z"):
            due = evidence.expired()
            freed = evidence.purge(due)
        self.assertEqual(freed, sum(size for _day, size in due))
        self.assertFalse(Path(self.old["path"]).exists())
        self.assertTrue(Path(self.new["path"]).is_dir())
        self.assertEqual([e["id"] for e in evidence.entries(self.project)], [self.new["id"]])
        self.assertEqual(evidence.load(self.project, self.new["id"])["command"], "echo new")
        with self.assertRaises(util.HarnessError):
            evidence.load(self.project, self.old["id"])

    def test_purging_nothing_changes_nothing(self):
        self.assertEqual(evidence.purge([]), 0)
        self.assertEqual(len(evidence.entries(self.project)), 2)


if __name__ == "__main__":
    import unittest

    unittest.main()
