import unittest

from interleave import parse_pairs, schedule, validate_schedule


class InterleaveTest(unittest.TestCase):
    def test_same_seed_reproduces_and_different_seed_differs(self):
        pairs = (("git", "layer"), ("git", "source"), ("layer", "source"))
        a = schedule(pairs, 4, seed=42)
        b = schedule(pairs, 4, seed=42)
        self.assertEqual(a, b)
        self.assertTrue(validate_schedule(a))
        orders = {
            seed: [
                [row["order"] for row in schedule([("git", "layer")], 4, seed=seed)]
            ]
            for seed in range(20)
        }
        distinct = {tuple(o[0][0] for o in value) for value in orders.values()}
        # The first arm of round 0 is drawn from the seed, so seeds do not all agree.
        self.assertGreater(len(distinct), 1)

    def test_every_round_runs_both_arms_and_alternates(self):
        rows = schedule([("git", "layer")], 4, seed=7)
        self.assertEqual(len(rows), 4)
        for row in rows:
            self.assertEqual(sorted(row["order"]), ["git", "layer"])
        firsts = [row["order"][0] for row in rows]
        self.assertEqual(firsts[0], firsts[2])
        self.assertEqual(firsts[1], firsts[3])
        self.assertNotEqual(firsts[0], firsts[1])

    def test_pairs_are_interleaved_across_rounds(self):
        pairs = parse_pairs("git:layer, git:source")
        rows = schedule(pairs, 3, seed=1)
        self.assertEqual(len(rows), 6)
        # Every pair appears once in each round.
        for round_index in range(3):
            seen = [r["pair"] for r in rows if r["round"] == round_index]
            self.assertEqual(sorted(seen), ["git-vs-layer", "git-vs-source"])
        # The pair order is shuffled per round: across several seeds at least one differs
        # from the seed-1 order, so shuffling really happens.
        orders = {seed: [r["pair"] for r in schedule(pairs, 2, seed=seed) if r["round"] == 1]
                  for seed in range(10)}
        self.assertGreater(len({tuple(v) for v in orders.values()}), 1)
        self.assertTrue(validate_schedule(rows))

    def test_not_alternating_draws_independently(self):
        rows = schedule([("git", "layer")], 8, seed=3, alternate=False)
        firsts = [row["order"][0] for row in rows]
        self.assertEqual(len(firsts), 8)
        self.assertTrue(all(f in ("git", "layer") for f in firsts))

    def test_reject_bad_inputs(self):
        with self.assertRaises(ValueError):
            parse_pairs("git:git")
        with self.assertRaises(ValueError):
            parse_pairs("")
        with self.assertRaises(ValueError):
            parse_pairs("git")
        with self.assertRaises(ValueError):
            schedule([("git", "layer")], 0)
        with self.assertRaises(ValueError):
            validate_schedule([{"round": 0, "pair": "git-vs-layer", "arms": ["git", "layer"], "order": ["git"]}])
        dup = [
            {"round": 0, "pair": "git-vs-layer", "arms": ["git", "layer"], "order": ["git", "layer"]},
            {"round": 0, "pair": "git-vs-layer", "arms": ["git", "layer"], "order": ["layer", "git"]},
        ]
        with self.assertRaises(ValueError):
            validate_schedule(dup)


if __name__ == "__main__":
    unittest.main()
