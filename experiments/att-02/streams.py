"""ATT-02 workload: synthetic ATT-01 event streams, fixed before any replay was run.

Every number here is an invented parameter, not a measurement of anybody's day. The digest of the
generated streams is pinned in protocol.json. Time is in working minutes from the start of the day.
"""
from __future__ import annotations

import hashlib
import json

DAY = 480
SEEDS = tuple(range(1, 21))


class Dice(object):
    """Deterministic draws from SHA-256, independent of the Python version."""

    def __init__(self, seed):
        self.seed, self.count = seed, 0

    def below(self, bound):
        self.count += 1
        raw = hashlib.sha256(("att02:%s:%d" % (self.seed, self.count)).encode()).digest()
        return int.from_bytes(raw[:8], "big") % bound

    def between(self, low, high):
        return low + self.below(high - low + 1)

    def chance(self, percent):
        return self.below(100) < percent


def need(at, name, kind="approval", deadline=None, harm=False, revision=1):
    return {"at": at, "task": "T-%s" % name, "kind": kind, "scope": "synthetic", "request": name,
            "revision": revision, "action": "needs_human", "active_harm": harm,
            "deadline": deadline, "reversible": kind == "verification", "owner": "human",
            "delay_cost": "synthetic", "recommendation": "synthetic", "evidence": "E-%s" % name}


def in_order(events):
    return sorted(events, key=lambda e: (e["at"], e["request"], e["revision"], e["action"]))


def mixed_day(seed):
    """An ordinary day: 24 items, 10% active harm, a quarter with a near deadline."""
    dice, events = Dice(seed), []
    for index in range(24):
        name = "M%02d" % index
        at = dice.between(0, DAY)
        roll = dice.below(100)
        kind = "approval" if roll < 50 else "verification" if roll < 80 else "blocker"
        harm = dice.chance(10)
        roll = dice.below(100)
        deadline = None
        if roll < 25:
            deadline = at + dice.between(30, 120)
        elif roll < 75:
            deadline = at + dice.between(121, 960)
        first = need(at, name, kind, deadline, harm)
        events.append(first)
        if dice.chance(15):                                     # the same request, seen again
            events.append(dict(first, at=at + dice.between(1, 60)))
        if dice.chance(10):                                     # noise that never needs a human
            events.append(dict(first, at=at, request=name + "-retry", action="auto_retry"))
        roll = dice.below(100)
        if roll < 15:                                           # the facts change
            events.append(dict(first, at=at + dice.between(10, 90), revision=2))
        elif roll < 25 and not harm:                            # the need goes away by itself
            events.append(dict(first, at=at + dice.between(10, 120), action="resolved"))
    return in_order(events)


def urgent_burst():
    """Ten urgent items in ten minutes, then six more just as a ten-item digest is being read."""
    events = [need(5 + 11 * i, "N%02d" % i, "verification") for i in range(10)]
    events += [need(60 + i, "U%02d" % i, harm=True, deadline=60 + i + 90) for i in range(10)]
    events += [need(121 + i, "V%02d" % i, harm=True, deadline=121 + i + 90) for i in range(6)]
    return in_order(events)


def deadline_between_windows():
    """Twelve non-urgent items, three per window, whose deadlines fall between two windows."""
    events = []
    for window in range(1, 5):
        for offset, after in ((90, 10), (60, 40), (30, 75)):
            at = window * 120 - offset
            events.append(need(at, "D%d-%02d" % (window, after), deadline=window * 120 + after))
    return in_order(events)


def all_urgent():
    return [need(10 + 28 * i, "A%02d" % i, harm=True, deadline=10 + 28 * i + 60) for i in range(16)]


def sparse():
    """One item per window: there is nothing to merge."""
    return [need(at, "S%d" % at, deadline=at + 600) for at in (40, 170, 300, 430)]


def window_pileup():
    """Fourteen slow decisions that could each wait for the window, but not all together."""
    return [need(5 + 8 * i, "P%02d" % i, "blocker", deadline=181 + i) for i in range(14)]


ADVERSARIAL = {
    "urgent_burst": urgent_burst,
    "deadline_between_windows": deadline_between_windows,
    "all_urgent": all_urgent,
    "sparse": sparse,
    "window_pileup": window_pileup,
}


def all_streams():
    streams = {"mixed_day/%02d" % seed: mixed_day(seed) for seed in SEEDS}
    streams.update((name, make()) for name, make in ADVERSARIAL.items())
    return streams


def digest():
    raw = json.dumps(all_streams(), sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(raw.encode()).hexdigest()


if __name__ == "__main__":
    print(digest())
