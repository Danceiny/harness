"""Opt-in #538 replay. No host admission or shared mount is modified."""
from collections import Counter, defaultdict
from dataclasses import dataclass
import json
import os
from pathlib import Path
import subprocess
import tempfile
from threading import RLock

from sim import Job, Simulator


@dataclass(frozen=True)
class Build:
    name: str
    project: str
    arrival: int
    prepare: int
    build: int
    history: tuple = ()

    def prediction(self):
        # Only previous, complete observations for this workload are eligible.
        if not self.history or len(self.history) < 2 or any(not isinstance(pair, (tuple, list)) or len(pair) != 2 or
                any(type(n) is not int or n < 0 for n in pair) for pair in self.history):
            return None
        return sum(map(sum, self.history)) / len(self.history)


class Budget(Simulator):
    def __init__(self, host, shares, predictions):
        super().__init__(slots=host, reserve=0, parent_slots=host)
        self.shares = shares
        self.predictions = predictions

    def ordered_waiters(self, now_ms):
        waiting = super().ordered_waiters(now_ms)
        # Promote a predicted quick check only while pressure is low. The
        # ordinary aging policy wins once any waiter reaches its hold time.
        if self.level == 'ok' and all(now_ms-j.arrive_ms < self.pressure_hold_ms for j in waiting):
            waiting.sort(key=lambda j: self.predictions[j.id] is None or self.predictions[j.id] > 100)
        return waiting

    def parent_heavy(self, parent):
        used = super().parent_heavy(parent)
        return self.parent_slots if used >= self.shares[parent] else used

    def admit(self, now_ms, level):
        self.level = level
        super().admit(now_ms, level)


def replay(tasks, host, shares, pressure=()):
    if not tasks or type(host) is not int or host < 1 or len({t.name for t in tasks}) != len(tasks):
        raise ValueError('need unique tasks and positive host capacity')
    projects = defaultdict(Counter)
    estimates = {}
    for t in tasks:
        if (not t.project or type(shares.get(t.project)) is not int or shares[t.project] < 1
                or any(type(v) is not int for v in (t.arrival, t.prepare, t.build))
                or min(t.arrival, t.prepare, t.build) < 0 or t.prepare+t.build == 0):
            raise ValueError('invalid costs or project share')
        estimates[t.name] = t.prediction()
        projects[t.project].update(prepare_ms=t.prepare, build_ms=t.build)

    results = {}
    for name, policy in [('direct', Simulator(len(tasks), policy='fifo')),
                         ('fixed', Simulator(host, policy='fifo')),
                         ('adaptive', Budget(host, shares, estimates))]:
        jobs = [Job(t.name, 'normal', t.arrival, t.prepare+t.build, t.project) for t in tasks]
        end = max(j.arrive_ms for j in jobs) + sum(j.duration_ms for j in jobs)
        end += policy.pressure_hold_ms
        result = policy.run(jobs, list(pressure), step_ms=1, max_ms=end)
        if any(j.finished_ms is None for j in jobs):
            raise RuntimeError('incomplete replay')
        results[name] = dict(peak=result.holders_max, end_ms=max(j.finished_ms for j in jobs),
                             wait_ms={j.id: j.wait_ms for j in jobs},
                             start_ms={j.id: j.started_ms for j in jobs})
    return dict(projects=dict(projects), prediction_ms=estimates,
                error_ms={t.name: None if estimates[t.name] is None else
                          t.prepare+t.build-estimates[t.name] for t in tasks}, policies=results)


class Service:
    """One coordinator owns the service and its disposable cache, never the checkout."""
    def __init__(self, workspace, cache_dir, stop):
        self.workspace = Path(workspace).resolve(strict=True)
        self.cache = tempfile.TemporaryFile(dir=cache_dir)
        self.stop = stop
        self.owners = Counter()
        self.lock = RLock()
        self.stopped = False

    def acquire(self, owner):
        with self.lock:
            if not owner or self.stopped:
                raise ValueError('missing owner or stopped service')
            self.owners[owner] += 1

    def release(self, owner):
        with self.lock:
            if not self.owners[owner]:
                raise ValueError('not a holder')
            self.owners[owner] -= 1
            if not self.owners[owner]:
                del self.owners[owner]
            if not self.owners:
                self.stop()
                self.stopped = True

    def reason(self):
        if self.owners:
            return 'leased'
        if not self.stopped:
            return 'running'
        try:
            def git(*args):
                return subprocess.check_output(['git', '-C', self.workspace, *args],
                                               stderr=subprocess.DEVNULL, timeout=10)
            if Path(os.fsdecode(git('rev-parse', '--show-toplevel').rstrip())).resolve() != self.workspace:
                return 'unknown'
            if git('status', '--porcelain', '--ignored', '--ignore-submodules=none',
                   '--untracked-files=all'):
                return 'dirty'
        except (OSError, subprocess.SubprocessError):
            return 'unknown'
        return 'candidate'

    def reclaim(self, apply=False):
        with self.lock:
            self.cache.flush()
            os.fsync(self.cache.fileno())
            def allocated():
                return os.fstat(self.cache.fileno()).st_blocks * 512
            before = allocated()
            reason = self.reason()
            if apply and reason == 'candidate':
                self.cache.truncate(0)
                os.fsync(self.cache.fileno())
                reason = 'reclaimed'
            return dict(reason=reason, allocated_bytes=before,
                        released_bytes=before-allocated(), owners=dict(self.owners))


if __name__ == '__main__':
    tasks = [Build('a', 'one', 0, 200, 400), Build('b', 'one', 0, 100, 300),
             Build('c', 'two', 0, 100, 200), Build('quick', 'two', 0, 10, 10, ((5, 10), (10, 15)))]
    print(json.dumps(replay(tasks, 2, {'one': 1, 'two': 1}), indent=2))
