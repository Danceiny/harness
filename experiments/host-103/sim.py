#!/usr/bin/env python3
"""HOST-103 (#103): deterministic admission-policy simulator and contention traces.

Mirrors the Rust policy in `rust/src/commands/resource.rs`:

* pressure levels `ok | elevated | critical` with hysteresis (two consecutive samples and a
  cooldown window), so a single spike never flips admission;
* an interactive reserve: interactive jobs skip the heavy ceiling and are ordered before heavy
  waiters;
* heavy priority `normal > low` plus aging (a waiting job's score grows with wait seconds, so no
  job starves), plus a bounded pressure hold (a heavy job is admitted after `pressure_hold_ms`
  even while pressure stays high);
* a per-parent slot budget: heavy children of one parent cannot occupy every slot, and an
  ineligible parent is skipped rather than blocking other parents (no deadlock);
* dead waiters are dropped from the queue and never block it.

Run `python3 experiments/host-103/sim.py` for the human table, `--json` for the machine report.
Standard library only, Python 3.9 compatible, deterministic (no wall clock).
"""

from __future__ import annotations

import json
import sys
from dataclasses import dataclass, field
from typing import Dict, List, Optional

SCHEMA = "harness.host103.replay/v1"
BASE_PRIORITY = {"interactive": 300.0, "normal": 200.0, "low": 100.0}


def heavy_limit(slots: int, level: str) -> int:
    """Mirror of the Rust `heavy_limit`: heavy jobs admitted at a pressure level.

    `ok` admits up to `slots` heavy holders (the P0 count); `elevated` one fewer; `critical`
    none until the bounded pressure hold lets an overdue job through. A single slot never stops.
    """
    if slots <= 1:
        return 1
    if level == "critical":
        return 0
    if level == "elevated":
        return max(0, slots - 1)
    return slots


@dataclass
class Pressure:
    """Hysteresis state for the pressure level (same rules as the Rust binary)."""

    level: str = "ok"
    pending: Optional[str] = None
    pending_count: int = 0
    changed_ms: Optional[int] = None
    changes: int = 0
    samples: int = 2
    cooldown_ms: int = 2000
    transitions: List[dict] = field(default_factory=list)

    def observe(self, raw: str, now_ms: int) -> str:
        if raw == self.level:
            self.pending = None
            self.pending_count = 0
            return self.level
        if self.pending == raw:
            self.pending_count += 1
        else:
            self.pending = raw
            self.pending_count = 1
        cooled = self.changed_ms is None or now_ms >= self.changed_ms + self.cooldown_ms
        if self.pending_count >= self.samples and cooled:
            self.transitions.append({"t": now_ms, "from": self.level, "to": raw})
            self.level = raw
            self.changed_ms = now_ms
            self.changes += 1
            self.pending = None
            self.pending_count = 0
        return self.level


@dataclass
class Job:
    id: str
    priority: str
    arrive_ms: int
    duration_ms: int
    parent: str
    dead: bool = False
    started_ms: Optional[int] = None
    finished_ms: Optional[int] = None
    wait_ms: int = 0

    def score(self, now_ms: int, aging_per_sec: float) -> float:
        return BASE_PRIORITY[self.priority] + (now_ms - self.arrive_ms) / 1000.0 * aging_per_sec


@dataclass
class SimResult:
    jobs: List[Job] = field(default_factory=list)
    pressure_changes: int = 0
    admission_events: List[dict] = field(default_factory=list)
    holders_max: int = 0
    max_heavy: int = 0
    dead_dropped: int = 0
    transitions: List[dict] = field(default_factory=list)


class Simulator:
    """Discrete-event simulator with explicit, deterministic tie-breaking."""

    def __init__(
        self,
        slots: int = 2,
        reserve: int = 1,
        parent_slots: int = 2,
        aging_per_sec: float = 10.0,
        pressure_samples: int = 2,
        pressure_cooldown_ms: int = 2000,
        pressure_hold_ms: int = 5000,
        policy: str = "policy",
    ) -> None:
        self.slots = slots
        # The reserve is extra capacity for interactive jobs; heavy jobs keep all `slots`.
        self.reserve = reserve if (policy != "fifo" and slots >= 2) else 0
        self.total = slots + self.reserve
        self.parent_slots = parent_slots
        self.aging_per_sec = aging_per_sec
        self.pressure_hold_ms = pressure_hold_ms
        self.policy = policy  # "policy" | "fifo" | "no_aging"
        self.pressure = Pressure(
            samples=1 if policy == "fifo" else pressure_samples,
            cooldown_ms=0 if policy == "fifo" else pressure_cooldown_ms,
        )
        self.holders: Dict[int, Job] = {}
        self.waiters: List[Job] = []
        self.jobs: List[Job] = []
        self.result = SimResult()

    def sampling(self) -> bool:
        return self.policy != "fifo"

    def observe(self, raw: str, now_ms: int) -> str:
        if self.policy == "fifo":
            return "ok"
        return self.pressure.observe(raw, now_ms)

    def heavy_holders(self) -> int:
        return sum(1 for job in self.holders.values() if job.priority != "interactive")

    def parent_heavy(self, parent: str) -> int:
        return sum(
            1
            for job in self.holders.values()
            if job.priority != "interactive" and job.parent == parent
        )

    def ordered_waiters(self, now_ms: int) -> List[Job]:
        if self.policy == "fifo":
            # No policy: pure arrival order, no interactive reserve, no priority, no aging.
            return sorted(self.waiters, key=lambda j: (j.arrive_ms, j.id))
        interactive = sorted(
            (j for j in self.waiters if j.priority == "interactive"),
            key=lambda j: (j.arrive_ms, j.id),
        )
        aging = 0.0 if self.policy == "no_aging" else self.aging_per_sec
        heavy = sorted(
            (j for j in self.waiters if j.priority != "interactive"),
            key=lambda j: (
                -j.score(now_ms, aging),
                -BASE_PRIORITY[j.priority],
                j.arrive_ms,
                j.id,
            ),
        )
        return interactive + heavy

    def admit(self, now_ms: int, level: str) -> None:
        ordered = self.ordered_waiters(now_ms)
        if self.policy in ("fifo", "no_aging"):
            limit = self.slots
        else:
            limit = heavy_limit(self.slots, level)
        for job in ordered:
            if len(self.holders) >= self.total:
                break
            free_any = next((i for i in range(self.total) if i not in self.holders), None)
            free_heavy = next((i for i in range(self.slots) if i not in self.holders), None)
            if job.priority == "interactive":
                free = free_any
            else:
                free = None
                if free_heavy is not None:
                    heavy = self.heavy_holders()
                    overdue = now_ms - job.arrive_ms >= self.pressure_hold_ms
                    if heavy < limit or (self.policy == "policy" and overdue and heavy < self.slots):
                        free = free_heavy
                if self.policy == "policy" and self.parent_heavy(job.parent) >= self.parent_slots:
                    free = None
            if free is None:
                continue
            job.started_ms = now_ms
            job.wait_ms = now_ms - job.arrive_ms
            self.holders[free] = job
            self.waiters.remove(job)
            self.result.admission_events.append(
                {
                    "t": now_ms,
                    "job": job.id,
                    "priority": job.priority,
                    "parent": job.parent,
                    "slot": free,
                }
            )
            self.result.holders_max = max(self.result.holders_max, len(self.holders))
            self.result.max_heavy = max(self.result.max_heavy, self.heavy_holders())

    def drop_dead(self) -> None:
        dead = [j for j in self.waiters if j.dead]
        for job in dead:
            self.waiters.remove(job)
            self.result.dead_dropped += 1

    def run(
        self,
        arrivals: List[Job],
        pressure_trace: List[dict],
        max_ms: int = 600000,
        step_ms: int = 20,
        deaths: Optional[List[dict]] = None,
    ) -> SimResult:
        """Advance by `step_ms`.

        Each entry in `pressure_trace` is one pressure *sample* at `t` (the raw level the host
        reports at that instant); the level holds between samples, which is how polling works.
        `deaths` marks a waiter dead at its `t`: the process was killed while waiting.
        """
        arrivals = sorted(arrivals, key=lambda j: (j.arrive_ms, j.id))
        samples = sorted(pressure_trace, key=lambda s: s["t"])
        deaths = sorted(deaths or [], key=lambda d: d["t"])
        level = "ok"
        next_arrival = 0
        sample_at = 0
        death_at = 0
        now = 0
        while now <= max_ms:
            while sample_at < len(samples) and samples[sample_at]["t"] <= now:
                level = self.observe(samples[sample_at]["level"], max(now, 0))
                sample_at += 1
            while death_at < len(deaths) and deaths[death_at]["t"] <= now:
                for job in self.waiters:
                    if job.id == deaths[death_at]["job"]:
                        job.dead = True
                death_at += 1
            while next_arrival < len(arrivals) and arrivals[next_arrival].arrive_ms <= now:
                job = arrivals[next_arrival]
                self.jobs.append(job)
                self.waiters.append(job)
                next_arrival += 1
            for slot, job in list(self.holders.items()):
                if job.finished_ms is not None and job.finished_ms <= now:
                    del self.holders[slot]
            self.drop_dead()
            self.admit(now, level)
            for job in self.holders.values():
                if job.finished_ms is None:
                    job.finished_ms = now + job.duration_ms
            if (
                next_arrival >= len(arrivals)
                and not self.waiters
                and not self.holders
                and sample_at >= len(samples)
            ):
                break
            now += step_ms
        self.result.jobs = self.jobs
        self.result.pressure_changes = self.pressure.changes
        self.result.transitions = list(self.pressure.transitions)
        return self.result


# --- traces --------------------------------------------------------------------------------------


def burst_trace() -> dict:
    """A burst of heavy jobs plus interactive probes arriving while the machine is saturated."""
    arrivals = [Job("heavy-%02d" % i, "normal", 0, 200, "task-burst") for i in range(10)]
    arrivals += [Job("probe-%02d" % i, "interactive", 50 + i * 150, 80, "probe") for i in range(6)]
    return {
        "name": "burst",
        "description": "10 heavy jobs at t=0 plus 6 interactive probes every 150 ms (2 slots, 1 reserved)",
        "arrivals": arrivals,
        "pressure": [],
        "slots": 2,
        "reserve": 1,
        "max_ms": 60000,
    }


def spike_trace() -> dict:
    """A single-sample spike, then sustained critical pressure, then recovery to ok."""
    arrivals = [Job("heavy-%02d" % i, "normal", 1000 + i * 100, 400, "task-spike") for i in range(6)]
    return {
        "name": "spike",
        "description": "a single critical sample at 300 ms (ok at 400), sustained critical samples from 800 to 2600 ms, recovery samples at 3400/3600/3800 ms; 6 heavy jobs arrive 1000..1500 ms",
        "arrivals": arrivals,
        "pressure": [
            {"t": 300, "level": "critical"},
            {"t": 400, "level": "ok"},
            {"t": 800, "level": "critical"},
            {"t": 1000, "level": "critical"},
            {"t": 1200, "level": "critical"},
            {"t": 1400, "level": "critical"},
            {"t": 1600, "level": "critical"},
            {"t": 1800, "level": "critical"},
            {"t": 2000, "level": "critical"},
            {"t": 2200, "level": "critical"},
            {"t": 2400, "level": "critical"},
            {"t": 2600, "level": "critical"},
            {"t": 3400, "level": "ok"},
            {"t": 3600, "level": "ok"},
            {"t": 3800, "level": "ok"},
        ],
        "slots": 2,
        "reserve": 0,
        "max_ms": 60000,
    }


def starvation_trace() -> dict:
    """A low-priority job arrives first while normal jobs keep arriving faster than service."""
    arrivals = [Job("low-00", "low", 0, 200, "task-low")]
    arrivals += [Job("normal-%02d" % i, "normal", i * 80, 200, "task-normal") for i in range(20)]
    return {
        "name": "starvation",
        "description": "one low-priority job at t=0 while 20 normal jobs arrive every 80 ms into one slot (200 ms each); aging 100/s",
        "arrivals": arrivals,
        "pressure": [],
        "slots": 1,
        "reserve": 0,
        "aging_per_sec": 100.0,
        "max_ms": 60000,
    }


def fanout_trace() -> dict:
    """One parent fanning out 4 heavy children into 4 slots while another parent needs one."""
    arrivals = [Job("child-%d" % i, "normal", 0, 500, "P-fan") for i in range(4)]
    arrivals.append(Job("other-0", "normal", 10, 100, "P-other"))
    return {
        "name": "fanout",
        "description": "P-fan starts 4 heavy children at t=0; P-other starts one at 10 ms; parent_slots=2",
        "arrivals": arrivals,
        "pressure": [],
        "parent_slots": 2,
        "slots": 4,
        "reserve": 0,
        "max_ms": 60000,
    }


def dead_waiter_trace() -> dict:
    """A waiter dies while waiting; the queue must not block behind it."""
    arrivals = [
        Job("holder-0", "normal", 0, 600, "p"),
        Job("doomed", "interactive", 50, 10, "q", dead=True),
        Job("after-0", "normal", 400, 100, "p"),
    ]
    return {
        "name": "dead_waiter",
        "description": "a doomed interactive waiter dies at 120 ms while holder-0 holds the single slot; after-0 arrives at 400 ms",
        "arrivals": arrivals,
        "pressure": [],
        "deaths": [{"t": 120, "job": "doomed"}],
        "slots": 1,
        "reserve": 0,
        "max_ms": 60000,
    }


TRACES = [burst_trace, spike_trace, starvation_trace, fanout_trace, dead_waiter_trace]


def percentile(values: List[float], pct: float) -> float:
    if not values:
        return 0.0
    ordered = sorted(values)
    rank = int(round((pct / 100.0) * (len(ordered) - 1)))
    return ordered[rank]


def simulate(trace: dict, policy: str) -> SimResult:
    sim = Simulator(
        slots=trace.get("slots", 2),
        reserve=trace.get("reserve", 1),
        parent_slots=trace.get("parent_slots", 2),
        aging_per_sec=trace.get("aging_per_sec", 10.0),
        pressure_samples=trace.get("pressure_samples", 2),
        pressure_cooldown_ms=trace.get("pressure_cooldown_ms", 2000),
        pressure_hold_ms=trace.get("pressure_hold_ms", 5000),
        policy=policy,
    )
    arrivals = [
        Job(j.id, j.priority, j.arrive_ms, j.duration_ms, j.parent, j.dead)
        for j in trace["arrivals"]
    ]
    return sim.run(
        arrivals,
        trace.get("pressure", []),
        max_ms=trace.get("max_ms", 60000),
        deaths=trace.get("deaths", []),
    )


def summarize(result: SimResult, prefix: str = "") -> dict:
    jobs = result.jobs
    interactive = [j for j in jobs if j.priority == "interactive"]
    heavy = [j for j in jobs if j.priority != "interactive"]
    low = [j for j in jobs if j.priority == "low"]
    admitted = [j for j in jobs if j.started_ms is not None]
    return {
        prefix + "pressure_changes": result.pressure_changes,
        prefix + "max_wait_ms": max((j.wait_ms for j in admitted), default=0),
        prefix + "max_heavy_wait_ms": max((j.wait_ms for j in heavy if j.started_ms is not None), default=0),
        prefix + "interactive_p95_ms": percentile([j.wait_ms for j in interactive if j.started_ms is not None], 95),
        prefix + "interactive_max_wait_ms": max((j.wait_ms for j in interactive if j.started_ms is not None), default=0),
        prefix + "low_wait_ms": max((j.wait_ms for j in low if j.started_ms is not None), default=None),
        prefix + "low_admitted": all(j.started_ms is not None for j in low) if low else True,
        prefix + "max_heavy_holders": result.max_heavy,
        prefix + "max_holders": result.holders_max,
        prefix + "admitted": len(admitted),
        prefix + "total_jobs": len(jobs),
        prefix + "dead_dropped": result.dead_dropped,
        prefix + "waits_ms": {j.id: j.wait_ms for j in jobs if j.started_ms is not None},
    }


def transitions(result: SimResult) -> List[dict]:
    return [dict(t) for t in result.transitions]


def run_all() -> dict:
    rows = []
    for factory in TRACES:
        trace = factory()
        policy = simulate(trace, "policy")
        fifo = simulate(trace, "fifo")
        row = {
            "trace": trace["name"],
            "description": trace["description"],
        }
        row.update(summarize(policy))
        row["transitions"] = transitions(policy)
        row["fifo"] = summarize(fifo)
        if trace["name"] == "starvation":
            no_aging = simulate(trace, "no_aging")
            row["no_aging"] = summarize(no_aging)
        # Dead waiters are dropped in the policy arm.
        rows.append(row)
    return {"schema": SCHEMA, "rows": rows}


def main(argv: List[str]) -> int:
    output = run_all()
    if "--json" in argv:
        print(json.dumps(output, indent=2))
        return 0
    for row in output["rows"]:
        fifo = row["fifo"]
        print(
            "%-12s policy: max_wait=%5dms interactive_p95=%4dms changes=%d low=%s | fifo: max_wait=%5dms interactive_p95=%4dms"
            % (
                row["trace"],
                row["max_wait_ms"],
                row["interactive_p95_ms"],
                row["pressure_changes"],
                row["low_wait_ms"],
                fifo["max_wait_ms"],
                fifo["interactive_p95_ms"],
            )
        )
        if "no_aging" in row:
            print(
                "%-12s no_aging: low_admitted=%s low_wait=%s | policy transitions=%s"
                % ("", row["no_aging"]["low_admitted"], row["no_aging"]["low_wait_ms"], row["transitions"])
            )
        elif row["transitions"]:
            print("%-12s transitions=%s" % ("", row["transitions"]))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
