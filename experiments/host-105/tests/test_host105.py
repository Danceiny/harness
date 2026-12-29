#!/usr/bin/env python3
"""HOST-105 (#105) tests: extended cache inputs, in-flight join and producer recovery, live-test
bypass, learned p95 costs and avoided executions — through the real `harness` binary.

Run: python3 experiments/host-105/tests/test_host105.py
Prints `ok - <name>` lines and a final `host105 tests: N/N passed` summary.
Standard library only; offline; never the real home or ~/.harness.
"""

from __future__ import annotations

import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
REPO = ROOT.parent.parent
sys.path.insert(0, str(ROOT))
sys.path.append(str(ROOT.parent))

import fixture  # noqa: E402
from fixture import (  # noqa: E402
    HANG_SECONDS,
    Sandbox,
    count_runs,
    evidence_of,
    git,
    have_binary,
    project_toml,
)
from side_by_side import side_by_side  # noqa: E402

BINARY = fixture.BINARY


def skip_without_binary(test):
    def wrapped(self):
        if not have_binary():
            self.skipTest("no HARNESS_BIN at %s" % BINARY)
        test(self)

    wrapped.__name__ = test.__name__
    return wrapped


def task_id_of(stdout: str) -> str:
    import re

    match = re.search(r"T-[a-z0-9-]+", stdout)
    if not match:
        raise AssertionError("no task id in:\n%s" % stdout)
    return match.group(0)


def wait_until(predicate, timeout=HANG_SECONDS, interval=0.05, what="condition"):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(interval)
    raise AssertionError("timed out waiting for %s" % what)


class InputsTest(unittest.TestCase):
    """Changed toolchain, file, env and dirty submodule inputs force misses; unchanged hits."""

    def setUp(self):
        self.box = Sandbox("host105-inputs-")

    def tearDown(self):
        self.box.close()

    def test_a_declared_file_change_misses_and_the_same_file_hits(self):
        counter = self.box.root / "runs"
        verify = "sh -c 'echo run >> %s'" % counter
        extra = '\n[[gates.input]]\nkind = "file"\nvalue = "Cargo.lock"\n'
        repo = self.box.repo("a", project_toml("h105a", verify, extra), files={"Cargo.lock": "lock-1\n"})
        first = self.box.run(["verify"], cwd=repo, check=True)
        self.assertEqual(count_runs(counter), 1)
        e1 = evidence_of(first.stdout)
        self.assertTrue(e1)
        hit = self.box.run(["verify"], cwd=repo, check=True)
        self.assertEqual(count_runs(counter), 1, "unchanged inputs must hit")
        self.assertIn("cached: unchanged since", hit.stdout)
        self.assertEqual(evidence_of(hit.stdout), e1)
        # The declared file changes: a miss, even though no tracked tree file changed.
        (repo / "Cargo.lock").write_text("lock-2\n", encoding="utf-8")
        miss = self.box.run(["verify"], cwd=repo, check=True)
        self.assertEqual(count_runs(counter), 2)
        self.assertNotIn("cached", miss.stdout)
        self.assertNotEqual(evidence_of(miss.stdout), e1)
        # Absent is its own state: removing the file misses again, then hits.
        (repo / "Cargo.lock").unlink()
        absent = self.box.run(["verify"], cwd=repo, check=True)
        self.assertEqual(count_runs(counter), 3)
        again = self.box.run(["verify"], cwd=repo, check=True)
        self.assertEqual(count_runs(counter), 3)
        self.assertIn("cached: unchanged since", again.stdout)
        self.assertEqual(evidence_of(again.stdout), evidence_of(absent.stdout))

    def test_a_toolchain_command_change_misses_and_back_hits(self):
        counter = self.box.root / "runs"
        verify = "sh -c 'echo run >> %s'" % counter
        marker = self.box.root / "toolchain.txt"
        marker.write_text("v1\n", encoding="utf-8")
        extra = '\n[[gates.input]]\nkind = "toolchain"\nvalue = "cat %s"\n' % marker
        repo = self.box.repo("b", project_toml("h105b", verify, extra))
        self.box.run(["verify"], cwd=repo, check=True)
        self.assertEqual(count_runs(counter), 1)
        self.box.run(["verify"], cwd=repo, check=True)
        self.assertEqual(count_runs(counter), 1, "same toolchain output hits")
        # Toolchain bump: miss.
        marker.write_text("v2\n", encoding="utf-8")
        self.box.run(["verify"], cwd=repo, check=True)
        self.assertEqual(count_runs(counter), 2, "a changed toolchain output must miss")
        # Back to the first toolchain: its receipt still stands for the same key.
        marker.write_text("v1\n", encoding="utf-8")
        self.box.run(["verify"], cwd=repo, check=True)
        self.assertEqual(count_runs(counter), 2, "the same toolchain output hits its receipt")
        # A failing toolchain command is unknown: every run misses, never a false hit.
        extra_fail = '\n[[gates.input]]\nkind = "toolchain"\nvalue = "cat %s; exit 3"\n' % marker
        repo2 = self.box.repo("b2", project_toml("h105b2", verify, extra_fail))
        self.box.run(["verify"], cwd=repo2, check=True)
        self.box.run(["verify"], cwd=repo2, check=True)
        self.assertEqual(count_runs(counter), 4, "unknown inputs force every run to miss")
        out = self.box.run(["verify"], cwd=repo2, check=True).stdout
        self.assertNotIn("cached", out)

    def test_a_declared_env_value_change_misses_and_secret_names_are_ignored(self):
        counter = self.box.root / "runs"
        verify = "sh -c 'echo run >> %s'" % counter
        extra = '\n[[gates.input]]\nkind = "env"\nvalue = "RUSTFLAGS"\n'
        repo = self.box.repo("c", project_toml("h105c", verify, extra))
        self.box.run(["verify"], cwd=repo, extra={"RUSTFLAGS": "-Copt=1"}, check=True)
        self.assertEqual(count_runs(counter), 1)
        self.box.run(["verify"], cwd=repo, extra={"RUSTFLAGS": "-Copt=1"}, check=True)
        self.assertEqual(count_runs(counter), 1, "same env hits")
        miss = self.box.run(["verify"], cwd=repo, extra={"RUSTFLAGS": "-Copt=2"}, check=True)
        self.assertEqual(count_runs(counter), 2, "a changed env value must miss")
        self.assertNotIn("cached", miss.stdout)
        # The raw value is never stored in the state files.
        costs = (self.box.home / "engineers")
        for path in costs.rglob("dod-costs.json"):
            text = path.read_text(encoding="utf-8")
            self.assertNotIn("-Copt=1", text)
            self.assertNotIn("-Copt=2", text)
        # A secret-looking env name is ignored: changing it does not miss and is never hashed.
        secret_extra = '\n[[gates.input]]\nkind = "env"\nvalue = "MY_API_TOKEN"\n'
        repo2 = self.box.repo("c2", project_toml("h105c2", verify, secret_extra))
        self.box.run(["verify"], cwd=repo2, extra={"MY_API_TOKEN": "aaa"}, check=True)
        self.assertEqual(count_runs(counter), 3)
        same = self.box.run(["verify"], cwd=repo2, extra={"MY_API_TOKEN": "bbb"}, check=True)
        self.assertEqual(count_runs(counter), 3, "a secret-looking env name is ignored")
        self.assertIn("cached: unchanged since", same.stdout)

    def test_a_dirty_submodule_misses_and_a_revert_hits(self):
        counter = self.box.root / "runs"
        verify = "sh -c 'echo run >> %s'" % counter
        sub = self.box.root / "sub-origin"
        sub.mkdir()
        git(sub, "init", "-q", "-b", "main")
        (sub / "lib.txt").write_text("one\n", encoding="utf-8")
        git(sub, "add", "-A")
        git(sub, "commit", "-q", "-m", "sub")
        repo = self.box.repo("d", project_toml("h105d", verify))
        # Add the submodule and commit the gitlink.
        env = os.environ.copy()
        env.update(fixture.GIT_ENV)
        subprocess.run(
            fixture.GIT + ["-C", str(repo), "-c", "protocol.file.allow=always", "submodule", "add", "-q", str(sub), "vendor/sub"],
            check=True,
            capture_output=True,
            env=env,
        )
        self.box.commit(repo, "add submodule")
        self.box.run(["verify"], cwd=repo, check=True)
        self.assertEqual(count_runs(counter), 1)
        self.box.run(["verify"], cwd=repo, check=True)
        self.assertEqual(count_runs(counter), 1, "a clean submodule hits")
        # An uncommitted edit inside the submodule: the superproject tree is unchanged, but the key moves.
        inside = repo / "vendor" / "sub" / "lib.txt"
        inside.write_text("two\n", encoding="utf-8")
        dirty = self.box.run(["verify"], cwd=repo, check=True)
        self.assertEqual(count_runs(counter), 2, "a dirty submodule must miss")
        self.assertNotIn("cached", dirty.stdout)
        # A second dirty run hits: the dirty state itself is the key.
        self.box.run(["verify"], cwd=repo, check=True)
        self.assertEqual(count_runs(counter), 2)
        # Revert: back to the clean key, which is remembered.
        inside.write_text("one\n", encoding="utf-8")
        reverted = self.box.run(["verify"], cwd=repo, check=True)
        self.assertEqual(count_runs(counter), 2, "reverting the submodule hits the clean receipt")
        self.assertIn("cached: unchanged since", reverted.stdout)

    def test_a_project_with_no_declarations_behaves_as_before(self):
        counter = self.box.root / "runs"
        verify = "sh -c 'echo run >> %s'" % counter
        repo = self.box.repo("e", project_toml("h105e", verify))
        first = self.box.run(["verify"], cwd=repo, check=True)
        self.assertRegex(first.stdout.strip().splitlines()[-1], r"^PASS verify \[E-\d{8}-[0-9a-f]{6}\] \d+\.\d+s$")
        hit = self.box.run(["verify"], cwd=repo, check=True)
        self.assertEqual(count_runs(counter), 1)
        line = hit.stdout.strip().splitlines()[-1]
        self.assertIn(" cached: unchanged since ", line)
        # The first hit has one completed sample: p95 is unknown, so the suffix says so and counts
        # the avoided run. A checkout with no sample at all prints the old line (RegressionTest).
        self.assertRegex(
            line,
            r"^PASS verify \[E-\d{8}-[0-9a-f]{6}\] cached: unchanged since \S+ \(p95 unknown: n=1<20; avoided 1 runs\)$",
            line,
        )
        self.assertEqual(evidence_of(hit.stdout), evidence_of(first.stdout))
        # The receipt key is the old one: a digest of command and content id only.
        cache_file = None
        for path in (self.box.home / "engineers").rglob("dod-cache.json"):
            cache_file = path
        self.assertIsNotNone(cache_file, "dod-cache.json was written")
        book = json.loads(cache_file.read_text(encoding="utf-8"))
        self.assertEqual(len(book), 1)
        self.assertEqual(len(next(iter(book))), 24, "the sealed key is a 24-character digest")


class JoinTest(unittest.TestCase):
    """Equivalent checks in flight run once; a failed producer is recovered, never masked."""

    def setUp(self):
        self.box = Sandbox("host105-join-")

    def tearDown(self):
        self.box.close()

    def _repo(self, name, body, extra="", files=None):
        counter = self.box.root / ("runs-" + name)
        # Record the start before the body runs, so a test can wait for the run to begin.
        verify = "sh -c 'echo run >> %s; %s'" % (counter, body)
        repo = self.box.repo(name, project_toml("h105-" + name, verify, extra), files=files)
        return repo, counter

    def _gated_repo(self, name):
        """A repo whose check records its start and then waits for `release-<name>` to exist.

        The handshake makes the overlap deterministic on a loaded machine: the producer is still
        running when the waiter joins, however slow the waiter's startup is.
        """
        counter = self.box.root / ("runs-" + name)
        release = self.box.root / ("release-" + name)
        body = "i=0; while [ ! -f %s ]; do i=$((i+1)); [ $i -gt 6000 ] && exit 7; sleep 0.2; done" % release
        repo, counter = self._repo(name, body)
        return repo, counter, release

    def _wait_claim(self, process, waiters=0):
        """Block until `process` has got there: the claim in flight exists and `waiters` more processes wait on it."""
        def claimed():
            files = list((self.box.home / "engineers").rglob("inflight/*.json"))
            for path in files:
                try:
                    record = json.loads(path.read_text(encoding="utf-8"))
                except ValueError:
                    continue
                if record.get("pid") and len(record.get("waiters") or []) >= waiters:
                    return True
            if process.poll() is not None:
                raise AssertionError("it ended (%s) and never got there:\n%s%s" % ((process.returncode,) + process.communicate()))
            return False

        wait_until(claimed, what="the producer's in-flight claim with %d waiter(s)" % waiters)

    @skip_without_binary
    def test_two_concurrent_verify_run_once_and_cite_the_same_evidence(self):
        repo, counter, release = self._gated_repo("join")
        first = self.box.spawn(["verify"], cwd=repo)
        self._wait_claim(first)
        second = self.box.spawn(["verify"], cwd=repo)
        self._wait_claim(second, waiters=1)
        release.write_text("go\n", encoding="utf-8")
        out1, err1 = first.communicate(timeout=HANG_SECONDS)
        out2, err2 = second.communicate(timeout=HANG_SECONDS)
        self.assertEqual(first.returncode, 0, out1 + err1)
        self.assertEqual(second.returncode, 0, out2 + err2)
        self.assertEqual(count_runs(counter), 1, "the command ran once")
        e1, e2 = evidence_of(out1), evidence_of(out2)
        self.assertTrue(e1 and e2)
        self.assertEqual(e1, e2, "both cite the same evidence: %s | %s" % (out1, out2))
        self.assertIn("joined in flight", out2, out2)

    @skip_without_binary
    def test_a_killed_producer_is_recovered_by_the_waiter(self):
        repo, counter, release = self._gated_repo("kill")
        first = self.box.spawn(["verify"], cwd=repo)
        # The claim is written before the command starts: it must have begun, or the waiter's run is the first.
        self._wait_claim(first)
        wait_until(lambda: count_runs(counter) == 1, what="the producer's command to begin")
        second = self.box.spawn(["verify"], cwd=repo)
        # Wait until the waiter stands on the claim before the producer dies: the waiter must be the
        # one that takes over. (Under load its startup can outlast a fixed sleep.)
        self._wait_claim(second, waiters=1)
        # Kill the producer and the shell it started: the whole process group. Nothing else ends it.
        os.killpg(first.pid, signal.SIGKILL)
        first.wait(timeout=HANG_SECONDS)
        release.write_text("go\n", encoding="utf-8")
        out2, err2 = second.communicate(timeout=HANG_SECONDS)
        self.assertEqual(second.returncode, 0, out2 + err2)
        self.assertEqual(count_runs(counter), 2, "the waiter re-ran the command after the producer died")
        self.assertNotIn("joined in flight", out2, out2)
        self.assertRegex(out2.strip().splitlines()[-1], r"PASS verify \[E-\d{8}-[0-9a-f]{6}\] \d+\.\d+s")

    @skip_without_binary
    def test_a_failing_producer_never_gives_the_waiter_a_pass(self):
        # `ok` does not exist: the command fails every time it runs.
        repo, counter = self._repo("fail", "sleep 1; test -f ok")
        first = self.box.spawn(["verify"], cwd=repo)
        self._wait_claim(first)
        second = self.box.spawn(["verify"], cwd=repo)
        out1, err1 = first.communicate(timeout=HANG_SECONDS)
        out2, err2 = second.communicate(timeout=HANG_SECONDS)
        self.assertNotEqual(first.returncode, 0, out1 + err1)
        self.assertNotEqual(second.returncode, 0, "a failed producer must not yield a pass: " + out2 + err2)
        self.assertIn("FAIL verify", out1)
        self.assertIn("FAIL verify", out2)
        self.assertEqual(count_runs(counter), 2, "the waiter ran the failing command itself")

    @skip_without_binary
    def test_a_waiter_that_pass_joins_does_not_take_a_second_place_slot(self):
        # One place slot for the whole place: a joiner holding a second slot would deadlock.
        repo, counter, release = self._gated_repo("slot")
        first = self.box.spawn(["verify"], cwd=repo, extra={"HARNESS_PLACE_SLOTS": "1"})
        self._wait_claim(first)
        second = self.box.spawn(["verify"], cwd=repo, extra={"HARNESS_PLACE_SLOTS": "1"})
        self._wait_claim(second, waiters=1)
        release.write_text("go\n", encoding="utf-8")
        out1, _ = first.communicate(timeout=HANG_SECONDS)
        out2, _ = second.communicate(timeout=HANG_SECONDS)
        self.assertEqual(first.returncode, 0, out1)
        self.assertEqual(second.returncode, 0, out2)
        self.assertEqual(count_runs(counter), 1, "one command run under the single slot")
        self.assertIn("joined in flight", out2, out2)


class LiveTest(unittest.TestCase):
    """A live check always runs: never cached, never joined, never remembered."""

    def setUp(self):
        self.box = Sandbox("host105-live-")

    def tearDown(self):
        self.box.close()

    @skip_without_binary
    def test_a_live_dod_item_runs_every_time_while_a_cached_one_hits(self):
        live_counter = self.box.root / "live-runs"
        cached_counter = self.box.root / "cached-runs"
        repo = self.box.repo("live", project_toml("h105-live", "true"))
        created = self.box.run(
            [
                "task",
                "new",
                "Live and cached",
                "--due",
                "2h",
                "--dod",
                "Live check passes",
                "--check",
                "Live check :: sh -c 'echo run >> %s'" % live_counter,
                "--dod",
                "Cached check passes",
                "--check",
                "Cached check :: sh -c 'echo run >> %s'" % cached_counter,
            ],
            cwd=repo,
        )
        task = task_id_of(created.stdout)
        for _ in range(2):
            self.box.run(["dod", "check", "--task", task], cwd=repo)
        self.assertEqual(count_runs(cached_counter), 1, "the non-live item is cached")
        self.assertEqual(count_runs(live_counter), 1, "a task item default is cached too")
        # Mark the project item live: edit the contract, then accept it as the human.
        (repo / ".harness" / "project.toml").write_text(
            project_toml(
                "h105-live",
                "true",
                '\n[[dod.item]]\nid = "liveitem"\ntext = "Live project check"\nrun = "sh -c \'echo run >> %s\'"\nlive = true\n'
                % (self.box.root / "live-project-runs")
                + '[[dod.item]]\nid = "cacheditem"\ntext = "Cached project check"\nrun = "sh -c \'echo run >> %s\'"\n'
                % (self.box.root / "cached-project-runs"),
            ),
            encoding="utf-8",
        )
        self.box.commit(repo, "project items")
        accepted = self.box.run(["init", "--accept"], cwd=repo, extra={"HARNESS_HUMAN_CHANNEL": "test"})
        self.assertEqual(accepted.returncode, 0, accepted.stdout + accepted.stderr)
        for _ in range(2):
            self.box.run(["dod", "check", "--task", task], cwd=repo)
        self.assertEqual(count_runs(self.box.root / "live-project-runs"), 2, "a live item runs on every check")
        self.assertEqual(count_runs(self.box.root / "cached-project-runs"), 1, "a non-live item stays cached")
        # `--no-run` (and the stop hook) never leaves a live item failing forever: it is skipped
        # with a clear reason, while the cached item is answered from its receipt.
        no_run = self.box.run(["dod", "check", "--no-run", "--task", task], cwd=repo)
        self.assertIn("SKIP  liveitem", no_run.stdout, no_run.stdout)
        self.assertIn("PASS  cacheditem", no_run.stdout, no_run.stdout)
        self.assertEqual(count_runs(self.box.root / "live-project-runs"), 2, "--no-run runs nothing")

    @skip_without_binary
    def test_a_live_gate_part_always_runs_while_other_parts_cache(self):
        live_counter = self.box.root / "part-live"
        cached_counter = self.box.root / "part-cached"
        other_counter = self.box.root / "part-other"
        extra = (
            '\n[[gates.part]]\nid = "livepart"\nrun = "sh -c \'echo run >> %s\'"\nreads = ["live/**"]\nlive = true\n'
            % live_counter
            + '[[gates.part]]\nid = "cachedpart"\nrun = "sh -c \'echo run >> %s\'"\nreads = ["cached/**"]\n'
            % cached_counter
            + '[[gates.part]]\nid = "otherpart"\nrun = "sh -c \'echo run >> %s\'"\nreads = ["other/**"]\n'
            % other_counter
        )
        repo = self.box.repo(
            "parts",
            project_toml("h105-parts", "sh -c 'echo whole >> %s'" % (self.box.root / "whole"), extra),
            files={"live/a.txt": "a\n", "cached/b.txt": "b\n", "other/c.txt": "c\n"},
        )
        # First run: nothing is remembered, so the whole gate runs (it includes the live part) and
        # seeds the non-live part. The live part is never remembered.
        first = self.box.run(["verify"], cwd=repo)
        self.assertEqual(first.returncode, 0, first.stdout + first.stderr)
        self.assertEqual(count_runs(self.box.root / "whole", "whole"), 1)
        self.assertEqual(count_runs(live_counter), 0, "the whole gate ran, not the part")
        # Second run: the live part runs on its own, the cached parts are reused, the whole is not
        # run again, and no whole receipt was written for a gate with a live part.
        second = self.box.run(["verify"], cwd=repo)
        self.assertEqual(second.returncode, 0, second.stdout + second.stderr)
        self.assertEqual(count_runs(live_counter), 1, "the live part ran")
        self.assertEqual(count_runs(self.box.root / "whole", "whole"), 1, "the whole did not run again")
        self.assertIn("ran livepart", second.stdout, second.stdout)
        self.assertIn("unchanged since they passed: cachedpart, otherpart", second.stdout, second.stdout)
        # Third run: the live part runs again; the cached part still never re-runs.
        third = self.box.run(["verify"], cwd=repo)
        self.assertEqual(third.returncode, 0, third.stdout + third.stderr)
        self.assertEqual(count_runs(live_counter), 2, "the live part runs on every verify")
        self.assertEqual(count_runs(cached_counter), 0, "the cached part never ran on its own")
        self.assertEqual(count_runs(other_counter), 0, "the other part never ran on its own")
        self.assertEqual(count_runs(self.box.root / "whole", "whole"), 1)
        # Change a cached file whose part is not live: that part runs; the live part runs anyway.
        (repo / "cached" / "b.txt").write_text("c\n", encoding="utf-8")
        changed = self.box.run(["verify"], cwd=repo)
        self.assertEqual(changed.returncode, 0, changed.stdout + changed.stderr)
        self.assertEqual(count_runs(cached_counter), 1, "the changed cached part ran")
        self.assertEqual(count_runs(other_counter), 0, "the untouched part stayed cached")
        self.assertEqual(count_runs(live_counter), 3, "the live part ran again")
        self.assertIn("ran livepart, cachedpart; unchanged since they passed: otherpart", changed.stdout, changed.stdout)

    @skip_without_binary
    def test_live_items_can_still_fail_and_are_not_masked_by_a_cache(self):
        live_counter = self.box.root / "live-fail"
        repo = self.box.repo(
            "livefail",
            project_toml(
                "h105-livefail",
                "true",
                '\n[[dod.item]]\nid = "liveness"\ntext = "Live probe"\nrun = "sh -c \'echo run >> %s; test -f ok\'"\nlive = true\n'
                % live_counter,
            ),
        )
        (repo / "ok").write_text("1\n", encoding="utf-8")
        self.box.commit(repo, "ok")
        created = self.box.run(["task", "new", "Live probe", "--due", "2h", "--dod", "probe"], cwd=repo)
        task = task_id_of(created.stdout)
        passed = self.box.run(["dod", "check", "--task", task], cwd=repo)
        self.assertIn("PASS  liveness", passed.stdout, passed.stdout + passed.stderr)
        self.assertEqual(count_runs(live_counter), 1)
        (repo / "ok").unlink()
        failed = self.box.run(["dod", "check", "--task", task], cwd=repo)
        self.assertEqual(failed.returncode, 2, failed.stdout + failed.stderr)
        self.assertIn("FAIL  liveness", failed.stdout)
        self.assertEqual(count_runs(live_counter), 2, "the live item ran again and saw the failure")


class CostTest(unittest.TestCase):
    """p95 learned from completed samples; hits and joins counted as avoided executions."""

    def setUp(self):
        self.box = Sandbox("host105-cost-")

    def tearDown(self):
        self.box.close()

    def _claimed(self, waiters=0):
        files = list((self.box.home / "engineers").rglob("inflight/*.json"))
        for path in files:
            try:
                record = json.loads(path.read_text(encoding="utf-8"))
            except ValueError:
                continue
            if record.get("pid") and len(record.get("waiters") or []) >= waiters:
                return True
        return False

    def _costs(self, repo, extra=None):
        env = {"PWD": str(repo)}
        result = self.box.run(["resource", "costs", "--json"], cwd=repo, extra=env)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return json.loads(result.stdout)

    @skip_without_binary
    def test_p95_and_avoided_executions_are_learned_and_shown(self):
        counter = self.box.root / "runs"
        repo = self.box.repo("costs", project_toml("h105-costs", "sh -c 'echo run >> %s'" % counter))
        first = self.box.run(["verify"], cwd=repo, check=True)
        self.assertNotIn("p95", first.stdout, "a fresh run prints no cost suffix")
        # One completion: p95 unknown (below 20 samples), a hit counts the avoided run only.
        hit = self.box.run(["verify"], cwd=repo, check=True)
        self.assertEqual(count_runs(counter), 1)
        self.assertIn("(p95 unknown: n=1<20; avoided 1 runs)", hit.stdout, hit.stdout)
        rows = self._costs(repo)["costs"]
        self.assertEqual(len(rows), 1)
        row = rows[0]
        self.assertEqual(row["part"], "verify")
        self.assertIn("echo run >>", row["command"])
        self.assertEqual(row["n"], 1)
        self.assertIsNone(row["p95_s"])
        self.assertEqual(row["unknown"], "n<20")
        self.assertEqual(row["hits"], 1)
        self.assertEqual(row["avoided_runs"], 1)
        self.assertIsNone(row["avoided_s"])
        self.assertEqual(row["avoided_unknown"], "p95 unknown")
        # A second, different key learns its own samples from the other checkout.
        repo2 = self.box.repo("costs2", project_toml("h105-costs2", "sh -c 'echo run >> %s'" % counter))
        self.box.run(["verify"], cwd=repo2, check=True)
        other = self._costs(repo2)["costs"]
        self.assertEqual(len(other), 1)
        self.assertEqual(other[0]["n"], 1)
        self.assertNotEqual(other[0]["key"], row["key"], "costs are per key, not per checkout")

    @skip_without_binary
    def test_a_joined_waiter_counts_as_an_avoided_execution(self):
        counter = self.box.root / "runs"
        release = self.box.root / "release-join-cost"
        body = "i=0; while [ ! -f %s ]; do i=$((i+1)); [ $i -gt 6000 ] && exit 7; sleep 0.2; done" % release
        repo = self.box.repo("join-cost", project_toml("h105-join-cost", "sh -c 'echo run >> %s; %s'" % (counter, body)))
        first = self.box.spawn(["verify"], cwd=repo)
        wait_until(lambda: self._claimed(waiters=0), what="the producer's in-flight claim")
        second = self.box.spawn(["verify"], cwd=repo)
        wait_until(lambda: self._claimed(waiters=1), what="a waiter on the claim")
        release.write_text("go\n", encoding="utf-8")
        out1, err1 = first.communicate(timeout=HANG_SECONDS)
        out2, err2 = second.communicate(timeout=HANG_SECONDS)
        self.assertEqual(first.returncode, 0, out1 + err1)
        self.assertEqual(second.returncode, 0, out2 + err2)
        self.assertEqual(count_runs(counter), 1)
        self.assertIn("joined in flight", out2)
        rows = self._costs(repo)["costs"]
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["n"], 1, "one real execution")
        self.assertEqual(rows[0]["hits"], 1, "the join counts as one avoided execution")
        self.assertEqual(rows[0]["avoided_runs"], 1)
        self.assertEqual(rows[0]["joined"], 1)

    @skip_without_binary
    def test_a_hand_checked_p95_fixture_is_read_by_the_command(self):
        # Twenty completed samples (0.1s..2.0s): nearest-rank p95 = round(0.95 × 20) = 19th = 19.0s.
        # Rather than waiting 200s, write the completed samples into the checkout's cost record
        # directly and check what `harness resource costs` and a cached hit report.
        counter = self.box.root / "runs"
        repo = self.box.repo("fixture", project_toml("h105-fixture", "sh -c 'echo run >> %s'" % counter))
        first = self.box.run(["verify"], cwd=repo, check=True)
        self.assertTrue(evidence_of(first.stdout))
        state = None
        for path in (self.box.home / "engineers").rglob("dod-costs.json"):
            state = path
        self.assertIsNotNone(state)
        book = json.loads(state.read_text(encoding="utf-8"))
        key = next(iter(book))
        book[key]["samples"] = list(range(1, 21))  # 1..20
        state.write_text(json.dumps(book), encoding="utf-8")
        rows = self._costs(repo)["costs"]
        row = [r for r in rows if r["n"] == 20][0]
        self.assertEqual(row["p95_s"], 19.0, "20 samples 1..20: 19th is 19")
        self.assertNotIn("unknown", row)
        hit = self.box.run(["verify"], cwd=repo, check=True)
        self.assertIn("(p95 19.0s, n=20; avoided 1 runs ≈ 19.0s)", hit.stdout, hit.stdout)
        self.assertEqual(count_runs(counter), 1)
        # Fifty samples 1..50: rank ceil(47.5) = 48 → 48.0s.
        book[key]["samples"] = list(range(1, 51))
        state.write_text(json.dumps(book), encoding="utf-8")
        row = [r for r in self._costs(repo)["costs"] if r["n"] == 50][0]
        self.assertEqual(row["p95_s"], 48.0, "50 samples 1..50: 48th is 48")
        # Nineteen samples is still unknown, never zero.
        book[key]["samples"] = list(range(1, 20))
        state.write_text(json.dumps(book), encoding="utf-8")
        row = [r for r in self._costs(repo)["costs"] if r["n"] == 19][0]
        self.assertIsNone(row["p95_s"])
        self.assertEqual(row["unknown"], "n<20")

    @skip_without_binary
    def test_the_command_accepts_a_dod_check_hit_and_counts_it(self):
        counter = self.box.root / "runs"
        repo = self.box.repo("dodtb", project_toml("h105-dod", "true"))
        created = self.box.run(
            ["task", "new", "Counted item", "--due", "2h", "--dod", "Counted check passes", "--check", "Counted :: sh -c 'echo run >> %s'" % counter],
            cwd=repo,
        )
        task = task_id_of(created.stdout)
        first = self.box.run(["dod", "check", "--task", task], cwd=repo)
        self.assertEqual(count_runs(counter), 1, first.stdout + first.stderr)
        second = self.box.run(["dod", "check", "--task", task], cwd=repo)
        self.assertIn("cached: unchanged since", second.stdout)
        self.assertIn("(p95 unknown: n=1<20; avoided 1 runs)", second.stdout)
        self.assertEqual(count_runs(counter), 1)
        rows = self._costs(repo)["costs"]
        self.assertEqual(rows[0]["avoided_runs"], 1)
        self.assertEqual(rows[0]["hits"], 1)
        # Plain output is readable too.
        plain = self.box.run(["resource", "costs"], cwd=repo)
        self.assertEqual(plain.returncode, 0)
        self.assertIn("D2 — ", plain.stdout)
        self.assertIn("p95 unknown", plain.stdout)


class RegressionTest(unittest.TestCase):
    """A project with no declarations and no submodules keeps its old behaviour."""

    def setUp(self):
        self.box = Sandbox("host105-reg-")

    def tearDown(self):
        self.box.close()

    @skip_without_binary
    def test_dod_check_cached_line_is_unchanged_without_samples_and_with_no_declarations(self):
        counter = self.box.root / "runs"
        repo = self.box.repo("reg", project_toml("h105-reg", "true"))
        created = self.box.run(
            ["task", "new", "Plain item", "--due", "2h", "--dod", "Plain check passes", "--check", "Plain :: sh -c 'echo run >> %s'" % counter],
            cwd=repo,
        )
        task = task_id_of(created.stdout)
        # Run the check, remove its sample (fresh checkout, no completed sample), hit: old line.
        self.box.run(["dod", "check", "--task", task], cwd=repo)
        for path in (self.box.home / "engineers").rglob("dod-costs.json"):
            path.unlink()
        hit = self.box.run(["dod", "check", "--task", task], cwd=repo)
        self.assertEqual(count_runs(counter), 1)
        lines = [line.strip() for line in hit.stdout.splitlines() if "cached: unchanged since" in line]
        self.assertEqual(len(lines), 1, hit.stdout)
        self.assertRegex(
            lines[0],
            r"^cached: unchanged since \d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$",
            "with no samples the detail line is exactly what it was before #105",
        )
        # The hit itself is counted as an avoided execution, with no p95 yet: the record holds the
        # run count and no avoided seconds, never a zero.
        costs = list((self.box.home / "engineers").rglob("dod-costs.json"))
        self.assertEqual(len(costs), 1)
        book = json.loads(costs[0].read_text(encoding="utf-8"))
        entry = next(iter(book.values()))
        self.assertEqual(entry["samples"], [])
        self.assertEqual(entry["avoided_runs"], 1)
        self.assertIsNone(entry["avoided_s"])

    @skip_without_binary
    def test_a_failure_is_never_cached_or_joined(self):
        counter = self.box.root / "runs"
        repo = self.box.repo(
            "fail",
            project_toml("h105-reg-fail", "sh -c 'echo run >> %s; test -f ok'" % counter),
            files={"ok": "1\n"},
        )
        (repo / "ok").unlink()
        first = self.box.run(["verify"], cwd=repo)
        self.assertNotEqual(first.returncode, 0)
        second = self.box.run(["verify"], cwd=repo)
        self.assertNotEqual(second.returncode, 0)
        self.assertEqual(count_runs(counter), 2, "a failure is not cached")


if __name__ == "__main__":

    class Result(unittest.TextTestResult):
        def addSuccess(self, test):
            super().addSuccess(test)
            print("ok - %s" % test._testMethodName)

        def addFailure(self, test, err):
            super().addFailure(test, err)
            print("not ok - %s" % test._testMethodName)

        def addError(self, test, err):
            super().addError(test, err)
            print("not ok - %s" % test._testMethodName)

        def addSkip(self, test, reason):
            super().addSkip(test, reason)
            print("skip - %s: %s" % (test._testMethodName, reason))

    runner = unittest.TextTestRunner(stream=sys.stdout, verbosity=2, resultclass=Result)
    wanted = [arg for arg in sys.argv[1:] if not arg.startswith("-")]
    if wanted:
        loader = unittest.defaultTestLoader
        tests = []
        for name in wanted:
            try:
                tests.append(loader.loadTestsFromName(name, sys.modules[__name__]))
            except Exception as error:  # noqa: BLE001
                print("not ok - %s: %s" % (name, error))
                sys.exit(1)
        suite = unittest.TestSuite(tests)
    else:
        suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    result = runner.run(side_by_side(suite))
    total = result.testsRun
    skipped = len(result.skipped)
    passed = total - len(result.failures) - len(result.errors) - skipped
    print("host105 tests: %d/%d passed" % (passed, total - skipped))
    sys.exit(0 if not result.failures and not result.errors else 1)
