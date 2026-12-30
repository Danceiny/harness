"""Seeded interleaved pair schedules for the paired rerun.

Each pair has two arms (for example Git and the LayerFS prepared environment).  The
first arm of each pair is drawn from the seed; with ``alternate=True`` (the
default) every following round runs the pair in the opposite order, so each pair
executes both orders alternately.  Rounds visit the pairs in a fresh seeded
shuffle, so the whole batch is interleaved rather than pair after pair.

The schedule depends only on ``(pairs, rounds, seed, alternate)``: the same
arguments reproduce the same order on any machine.
"""

import random

DEFAULT_PAIRS = (("git", "layer"), ("git", "source"), ("layer", "source"))


def parse_pairs(text):
    """Parse ``git:layer,git:source`` into a tuple of arm pairs."""
    pairs = []
    for item in text.split(","):
        item = item.strip()
        if not item:
            continue
        first, sep, second = item.partition(":")
        first, second = first.strip(), second.strip()
        if not sep or not first or not second or first == second:
            raise ValueError("a pair is two different arms as a:b")
        pairs.append((first, second))
    if not pairs:
        raise ValueError("at least one pair is needed")
    return tuple(pairs)


def schedule(pairs, rounds, seed=0, alternate=True):
    """Return the flat execution order: one row per pair per round.

    Each row is ``{round, pair, arms, order}`` where ``order`` lists the two arm
    names to run back to back for that pair in that round.  Pairs are visited in
    a seeded shuffle each round; within a pair the first arm alternates with the
    round index when ``alternate`` is true.
    """
    if rounds < 1:
        raise ValueError("need at least one round")
    pairs = tuple(tuple(pair) for pair in pairs)
    for a, b in pairs:
        if not a or not b or a == b:
            raise ValueError("pair arms must be two different names")
    rng = random.Random(seed)
    firsts = {pair: (pair[0] if rng.random() < 0.5 else pair[1]) for pair in pairs}
    rows = []
    for round_index in range(rounds):
        ordered = list(pairs)
        rng.shuffle(ordered)
        for a, b in ordered:
            if alternate:
                first = firsts[(a, b)] if round_index % 2 == 0 else (
                    b if firsts[(a, b)] == a else a
                )
            else:
                first = a if rng.random() < 0.5 else b
            second = b if first == a else a
            rows.append(
                {
                    "round": round_index,
                    "pair": f"{a}-vs-{b}",
                    "arms": [a, b],
                    "order": [first, second],
                }
            )
    return rows


def validate_schedule(rows):
    """Check a schedule is well formed, covers both arms per pair-round, with unique keys."""
    seen = set()
    for row in rows:
        arms = row["arms"]
        order = row["order"]
        if len(arms) != 2 or len(set(arms)) != 2:
            raise ValueError(f"pair {row['pair']} is not two distinct arms")
        if sorted(order) != sorted(arms):
            raise ValueError(f"round of {row['pair']} does not run both arms: {order}")
        key = (row["pair"], row["round"])
        if key in seen:
            raise ValueError(f"duplicate round {row['round']} for {row['pair']}")
        seen.add(key)
    return True
