#!/usr/bin/env python3
"""HOST-103 (#103) tests: pressure with hysteresis, interactive reserve, priority and aging,
parent budget and dead waiters, on the deterministic simulator and (when HARNESS_BIN is set) the
real binary's pressure fixture override.

Run: python3 experiments/host-103/tests/test_host103.py
Prints `ok - <name>` lines and a final `host103 tests: N/N passed` summary.
Standard library only; offline; never the real home or ~/.harness.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
REPO = ROOT.parent.parent
sys.path.insert(0, str(ROOT))

import sim  # noqa: E402

BINARY = os.environ.get("HARNESS_BIN") or str(REPO / "target" / "debug" / "harness")

# Ends what hangs, and says nothing else: how long a program takes is the machine's business.
HANG_SECONDS = 600


def trace(name: str) -> dict:
    return next(factory() for factory in sim.TRACES if factory()["name"] == name)


class PressureTest(unittest.TestCase):
    def test_single_spike_does_not_flip_level(self):
        pressure = sim.Pressure(samples=2, cooldown_ms=2000)
        self.assertEqual(pressure.observe("critical", 0), "ok")
        self.assertEqual(pressure.observe("ok", 100), "ok")
        self.assertEqual(pressure.observe("critical", 200), "ok")
        self.assertEqual(pressure.changes, 0)

    def test_two_consecutive_samples_flip_and_record_transition(self):
        pressure = sim.Pressure(samples=2, cooldown_ms=0)
        self.assertEqual(pressure.observe("critical", 0), "ok")
        self.assertEqual(pressure.observe("critical", 100), "critical")
        self.assertEqual(pressure.changes, 1)
        self.assertEqual(pressure.transitions, [{"t": 100, "from": "ok", "to": "critical"}])

    def test_cooldown_prevents_a_rapid_flip(self):
        pressure = sim.Pressure(samples=2, cooldown_ms=2000)
        self.assertEqual(pressure.observe("elevated", 0), "ok")
        self.assertEqual(pressure.observe("elevated", 100), "elevated")
        # Recovery samples inside the cooldown do not flip; after it they do.
        self.assertEqual(pressure.observe("ok", 1000), "elevated")
        self.assertEqual(pressure.observe("ok", 1200), "elevated")
        self.assertEqual(pressure.changes, 1)
        self.assertEqual(pressure.observe("ok", 2200), "ok")
        self.assertEqual(pressure.changes, 2)

    def test_flapping_input_does_not_oscillate_admission(self):
        # A raw signal alternating every sample never repeats, so hysteresis holds `ok`.
        pressure = sim.Pressure(samples=2, cooldown_ms=0)
        level = "ok"
        for i in range(40):
            level = pressure.observe("critical" if i % 2 else "ok", i * 100)
        self.assertEqual(level, "ok")
        self.assertEqual(pressure.changes, 0)

    def test_spike_trace_has_at_most_two_level_changes(self):
        result = sim.simulate(trace("spike"), "policy")
        self.assertEqual(result.pressure_changes, 2)
        self.assertEqual(
            result.transitions,
            [
                {"t": 1000, "from": "ok", "to": "critical"},
                {"t": 3600, "from": "critical", "to": "ok"},
            ],
        )
        # The single critical sample at 300 ms never flipped the level.
        self.assertEqual(len(result.transitions), 2)

    def test_heavy_limit_by_level(self):
        self.assertEqual(sim.heavy_limit(2, "ok"), 2)
        self.assertEqual(sim.heavy_limit(2, "elevated"), 1)
        self.assertEqual(sim.heavy_limit(2, "critical"), 0)
        self.assertEqual(sim.heavy_limit(4, "ok"), 4)
        self.assertEqual(sim.heavy_limit(4, "elevated"), 3)
        self.assertEqual(sim.heavy_limit(4, "critical"), 0)
        # One slot never stops: no spare capacity exists to reserve.
        self.assertEqual(sim.heavy_limit(1, "critical"), 1)

    def test_critical_pressure_admits_after_bounded_hold(self):
        arrivals = [sim.Job("heavy-00", "normal", 0, 100, "p")]
        result = sim.simulate(
            {
                "name": "hold",
                "arrivals": arrivals,
                "pressure": [
                    {"t": -200, "level": "critical"},
                    {"t": -100, "level": "critical"},
                    {"t": 200, "level": "critical"},
                    {"t": 400, "level": "critical"},
                    {"t": 600, "level": "critical"},
                    {"t": 800, "level": "critical"},
                    {"t": 1000, "level": "critical"},
                ],
                "slots": 2,
                "reserve": 0,
                "pressure_hold_ms": 500,
                "max_ms": 5000,
            },
            "policy",
        )
        self.assertEqual(result.pressure_changes, 1)
        job = result.jobs[0]
        self.assertIsNotNone(job.started_ms, "the heavy job was never admitted under critical pressure")
        self.assertGreaterEqual(job.wait_ms, 500)
        self.assertLess(job.wait_ms, 1500)

    def test_pressure_never_kills_a_running_job(self):
        arrivals = [sim.Job("long", "normal", 0, 2000, "p")]
        result = sim.simulate(
            {
                "name": "kill",
                "arrivals": arrivals,
                "pressure": [
                    {"t": 0, "level": "ok"},
                    {"t": 200, "level": "critical"},
                    {"t": 400, "level": "critical"},
                ],
                "slots": 2,
                "reserve": 0,
                "max_ms": 5000,
            },
            "policy",
        )
        job = result.jobs[0]
        self.assertEqual(job.started_ms, 0)
        self.assertEqual(job.finished_ms, 2000)
        self.assertEqual(result.holders_max, 1)


class InteractiveTest(unittest.TestCase):
    def test_interactive_p95_is_better_than_fifo(self):
        burst = trace("burst")
        policy = sim.summarize(sim.simulate(burst, "policy"))
        fifo = sim.summarize(sim.simulate(burst, "fifo"))
        self.assertEqual(policy["admitted"], policy["total_jobs"])
        self.assertEqual(fifo["admitted"], fifo["total_jobs"])
        self.assertLess(policy["interactive_p95_ms"], fifo["interactive_p95_ms"])
        self.assertLessEqual(policy["interactive_p95_ms"], 50)
        self.assertGreaterEqual(fifo["interactive_p95_ms"], 500)

    def test_interactive_jobs_are_never_queued_behind_heavy_jobs(self):
        burst = trace("burst")
        result = sim.simulate(burst, "policy")
        events = result.admission_events
        # Every interactive probe was admitted as soon as it arrived (no heavy job ahead of it
        # in the same instant, and its wait is a single 20 ms tick at most).
        probes = [j for j in result.jobs if j.priority == "interactive"]
        self.assertEqual(len(probes), 6)
        for job in probes:
            self.assertLessEqual(job.wait_ms, 20, "%s waited %d ms" % (job.id, job.wait_ms))
        # Heavy jobs never exceed the slot count; the interactive reserve is extra capacity.
        self.assertLessEqual(result.max_heavy, 2)
        self.assertLessEqual(result.holders_max, 3)
        # And an interactive job can start while the heavy slots are both occupied.
        hold = sim.simulate(
            {
                "name": "reserve",
                "arrivals": [
                    sim.Job("heavy-a", "normal", 0, 1000, "p"),
                    sim.Job("heavy-b", "normal", 0, 1000, "p"),
                    sim.Job("probe", "interactive", 100, 60, "q"),
                ],
                "pressure": [],
                "slots": 2,
                "reserve": 1,
                "max_ms": 5000,
            },
            "policy",
        )
        probe = [j for j in hold.jobs if j.id == "probe"][0]
        self.assertLessEqual(probe.wait_ms, 20)
        self.assertEqual(hold.holders_max, 3)
        self.assertEqual(hold.max_heavy, 2)
        # Total elapsed does not change: the heavy jobs still finish at 1000.
        for heavy in [j for j in hold.jobs if j.id.startswith("heavy")]:
            self.assertEqual(heavy.finished_ms, 1000)
        # In the no-policy baseline the same probe waits behind the heavy job.
        fifo = sim.simulate(
            {
                "name": "reserve",
                "arrivals": [
                    sim.Job("heavy-a", "normal", 0, 1000, "p"),
                    sim.Job("heavy-b", "normal", 0, 1000, "p"),
                    sim.Job("probe", "interactive", 100, 60, "q"),
                ],
                "pressure": [],
                "slots": 2,
                "reserve": 0,
                "max_ms": 5000,
            },
            "fifo",
        )
        probe = [j for j in fifo.jobs if j.id == "probe"][0]
        self.assertGreaterEqual(probe.wait_ms, 800)


class PriorityAgingTest(unittest.TestCase):
    def test_priority_orders_normal_before_low(self):
        result = sim.simulate(
            {
                "name": "order",
                "arrivals": [
                    sim.Job("low", "low", 0, 100, "p"),
                    sim.Job("normal", "normal", 100, 100, "p"),
                ],
                "pressure": [],
                "slots": 1,
                "reserve": 0,
                "aging_per_sec": 0.0,
                "max_ms": 5000,
            },
            "policy",
        )
        events = result.admission_events
        self.assertEqual([e["job"] for e in events], ["low", "normal"])
        # Wait: the low job arrived first so it takes the free slot at t=0. The ordering shows
        # when both wait: hold the single slot first.
        result = sim.simulate(
            {
                "name": "order-wait",
                "arrivals": [
                    sim.Job("holder", "normal", 0, 500, "p"),
                    sim.Job("low", "low", 50, 100, "q"),
                    sim.Job("normal", "normal", 100, 100, "q"),
                ],
                "pressure": [],
                "slots": 1,
                "reserve": 0,
                "aging_per_sec": 0.0,
                "max_ms": 5000,
            },
            "policy",
        )
        order = [e["job"] for e in result.admission_events]
        self.assertEqual(order, ["holder", "normal", "low"])

    def test_aging_lifts_a_waiting_low_job_above_new_normal_arrivals(self):
        starvation = trace("starvation")
        policy = sim.simulate(starvation, "policy")
        no_aging = sim.simulate(starvation, "no_aging")
        low = [j for j in policy.jobs if j.id == "low-00"][0]
        low_no_aging = [j for j in no_aging.jobs if j.id == "low-00"][0]
        self.assertIsNotNone(low.started_ms, "the low job starved under the policy")
        self.assertTrue(all(j.started_ms is not None for j in policy.jobs))
        # Aging cuts the low job's wait against the unaged priority queue.
        self.assertLess(low.wait_ms, low_no_aging.wait_ms)
        self.assertLessEqual(low.wait_ms, 3000)

    def test_bounded_waiting_every_job_runs_in_every_trace(self):
        for factory in sim.TRACES:
            item = factory()
            result = sim.simulate(item, "policy")
            missing = [j.id for j in result.jobs if j.started_ms is None and not j.dead]
            self.assertEqual(missing, [], "%s: %s never started" % (item["name"], missing))

    def test_max_wait_is_bounded_under_continuous_arrivals(self):
        starvation = trace("starvation")
        policy = sim.simulate(starvation, "policy")
        # 21 jobs of 200 ms on one slot is 4200 ms of work; the policy's oldest check is the
        # low job, and every job is admitted within the workload horizon.
        self.assertLessEqual(policy.jobs[0].wait_ms, 4300)
        for job in policy.jobs:
            self.assertLessEqual(job.wait_ms, 4300, "%s waited %d" % (job.id, job.wait_ms))


class ParentBudgetTest(unittest.TestCase):
    def test_parent_budget_caps_one_parents_fan_out(self):
        fanout = trace("fanout")
        result = sim.simulate(fanout, "policy")
        p_fan_holders = 0
        max_fan = 0
        for event in result.admission_events:
            if event["parent"] == "P-fan":
                pass
        # At no instant do more than parent_slots (2) heavy children of P-fan hold a slot.
        # Re-simulate and count holders per parent on each admission event.
        sim_instance = sim.Simulator(
            slots=4, reserve=0, parent_slots=2, policy="policy"
        )
        arrivals = [
            sim.Job(j.id, j.priority, j.arrive_ms, j.duration_ms, j.parent)
            for j in fanout["arrivals"]
        ]

        # Track the holder count directly by stepping the simulator.
        counts = []

        original_admit = sim_instance.admit

        def recording_admit(now_ms, level):
            original_admit(now_ms, level)
            fan = sum(
                1
                for job in sim_instance.holders.values()
                if job.priority != "interactive" and job.parent == "P-fan"
            )
            counts.append(fan)

        sim_instance.admit = recording_admit
        sim_instance.run(arrivals, [], max_ms=fanout["max_ms"])
        self.assertLessEqual(max(counts), 2)
        self.assertEqual(max(counts), 2)
        self.assertTrue(all(j.started_ms is not None for j in sim_instance.jobs))
        
    def test_ineligible_parent_is_skipped_not_deadlocking_others(self):
        fanout = trace("fanout")
        result = sim.simulate(fanout, "policy")
        other = [j for j in result.jobs if j.id == "other-0"][0]
        # P-fan's 4 children want slots 0..3; P-fan is capped at 2, so P-other gets a slot at once.
        self.assertEqual(other.started_ms, 20)
        self.assertEqual(result.max_heavy, 3)

    def test_children_of_a_parent_do_not_deadlock_each_other(self):
        fanout = trace("fanout")
        result = sim.simulate(fanout, "policy")
        self.assertTrue(all(j.started_ms is not None for j in result.jobs))
        # All 4 P-fan children complete sequentially across 2 concurrently allowed slots.
        children = sorted((j.started_ms, j.finished_ms) for j in result.jobs if j.parent == "P-fan")
        self.assertEqual(len(children), 4)
        self.assertLessEqual(max(f for _, f in children), 1500)


class DeadWaiterTest(unittest.TestCase):
    def test_dead_waiter_is_dropped_and_does_not_block_the_queue(self):
        item = trace("dead_waiter")
        result = sim.simulate(item, "policy")
        doomed = [j for j in result.jobs if j.id == "doomed"][0]
        self.assertIsNone(doomed.started_ms)
        self.assertEqual(result.dead_dropped, 1)
        after = [j for j in result.jobs if j.id == "after-0"][0]
        # holder-0 runs 0..600; after-0 waits for the slot, not for the dead waiter.
        self.assertEqual(after.started_ms, 600)
        self.assertEqual(after.wait_ms, 200)


class ReplaySummaryTest(unittest.TestCase):
    def test_deterministic_replay(self):
        first = json.dumps(sim.run_all(), sort_keys=True)
        second = json.dumps(sim.run_all(), sort_keys=True)
        self.assertEqual(first, second)

    def test_replay_proves_bounded_wait_oscillation_and_p95(self):
        report = sim.run_all()
        self.assertEqual(report["schema"], "harness.host103.replay/v1")
        rows = {row["trace"]: row for row in report["rows"]}
        burst = rows["burst"]
        self.assertEqual(burst["admitted"], burst["total_jobs"])
        self.assertLess(burst["interactive_p95_ms"], burst["fifo"]["interactive_p95_ms"])
        spike = rows["spike"]
        self.assertLessEqual(spike["pressure_changes"], 2)
        self.assertEqual(spike["admitted"], spike["total_jobs"])
        starvation = rows["starvation"]
        self.assertTrue(starvation["low_admitted"])
        self.assertLess(starvation["low_wait_ms"], starvation["no_aging"]["low_wait_ms"])
        fanout = rows["fanout"]
        self.assertEqual(fanout["max_heavy_holders"], 3)
        dead = rows["dead_waiter"]
        self.assertEqual(dead["dead_dropped"], 1)
        self.assertEqual(dead["admitted"], dead["total_jobs"] - 1)


class BinaryParityTest(unittest.TestCase):
    """The real binary's pressure fixture override behaves like the simulator's rules."""

    def run_binary(self, root: Path, args, extra=None):
        env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": str(root),
            "HARNESS_HOME": str(root),
            "HARNESS_RESOURCE_SLOTS": "2",
            "HARNESS_RESOURCE_JOBS": "2",
            "HARNESS_RESOURCE_PRESSURE_FILE": str(root / "pressure.json"),
            "HARNESS_RESOURCE_PRESSURE_SAMPLES": "2",
            "HARNESS_RESOURCE_PRESSURE_COOLDOWN_MS": "0",
            "HARNESS_RESOURCE_PRESSURE_INTERVAL_MS": "0",
        }
        if extra:
            env.update(extra)
        return subprocess.run(
            [BINARY] + list(args), capture_output=True, text=True, cwd=str(root), env=env, timeout=HANG_SECONDS
        )

    def test_binary_pressure_fixture_hysteresis(self):
        if not os.path.exists(BINARY):
            self.skipTest("no HARNESS_BIN at %s" % BINARY)
        with tempfile.TemporaryDirectory(prefix="host103-bin-") as tmp:
            root = Path(tmp)
            (root / "pressure.json").write_text(json.dumps({"level": "critical"}), encoding="utf-8")
            first = self.run_binary(root, ["resource", "status"])
            self.assertEqual(first.returncode, 0, first.stderr)
            status = json.loads(first.stdout)
            for key in ("slots", "cpus", "memory_kib", "filesystem", "entries", "pressure",
                        "interactive_slots", "parent_slots", "waiters", "heavy_limit"):
                self.assertIn(key, status)
            self.assertEqual(status["pressure"]["source"], "fixture")
            # One sample is not enough: still ok, the pending level is critical.
            self.assertEqual(status["pressure"]["level"], "ok")
            self.assertEqual(status["pressure"]["pending"], "critical")
            self.assertEqual(status["pressure"]["pending_count"], 1)
            second = self.run_binary(root, ["resource", "status"])
            status = json.loads(second.stdout)
            self.assertEqual(status["pressure"]["level"], "critical")
            self.assertEqual(status["pressure"]["changes"], 1)
            self.assertEqual(status["heavy_limit"], 0)
            # Missing fixture reads as not available and, after the same two-sample rule,
            # returns to ok without blocking anything.
            (root / "pressure.json").unlink()
            missing = self.run_binary(root, ["resource", "status"])
            status = json.loads(missing.stdout)
            self.assertFalse(status["pressure"]["available"])
            self.assertEqual(status["pressure"]["pending"], "ok")
            missing = self.run_binary(root, ["resource", "status"])
            status = json.loads(missing.stdout)
            self.assertEqual(status["pressure"]["level"], "ok")
            self.assertEqual(status["pressure"]["changes"], 2)

    def test_binary_exposes_priority_flags(self):
        if not os.path.exists(BINARY):
            self.skipTest("no HARNESS_BIN at %s" % BINARY)
        with tempfile.TemporaryDirectory(prefix="host103-help-") as tmp:
            proc = subprocess.run(
                [BINARY, "resource", "run", "--help"], capture_output=True, text=True, timeout=HANG_SECONDS
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            for flag in ("--priority", "--interactive", "--parent", "--task"):
                self.assertIn(flag, proc.stdout)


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
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    result = runner.run(suite)
    total = result.testsRun
    skipped = len(result.skipped)
    passed = total - len(result.failures) - len(result.errors) - skipped
    print("host103 tests: %d/%d passed" % (passed, total - skipped))
    sys.exit(0 if not result.failures and not result.errors else 1)
