#!/usr/bin/env python3
"""Tests for the frozen RSI-008 must-have checker (experiments/rsi-008/must_have.py).

Standard library only; no network, no real home.
"""

import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

import must_have  # noqa: E402


def facts(**overrides):
    base = {
        "task_id": "T-demo",
        "title": "Add retry",
        "state": "active",
        "goal": "Stop the double charge when the gateway times out.",
        "dod": [
            {"id": "D1", "text": "Retries proven", "status": "open"},
            {"id": "D2", "text": "Docs updated", "status": "open"},
        ],
        "next_step": "Write the failing assertion",
        "pending_approvals": ["R-20261218-abc123"],
        "blocked": None,
        "contract_dispute": False,
    }
    base.update(overrides)
    return base


GOOD = """[harness] You are Ada.
Task in hand: T-demo [active P0] — Add retry — due in 3h [sprint].
  Goal: Stop the double charge when the gateway times out.
  Still to prove: D1 Retries proven; D2 Docs updated
  Next: Write the failing assertion
  Auth: approvals pending: R-20261218-abc123 (publish); contract in force."""


class MustHaveTest(unittest.TestCase):
    def test_a_complete_brief_has_no_problems(self):
        self.assertEqual(must_have.must_have_problems(facts(), GOOD), [])
        self.assertFalse(must_have.veto(facts(), GOOD))

    def test_a_missing_goal_is_vetoed(self):
        text = "\n".join(l for l in GOOD.splitlines() if "Goal:" not in l)
        self.assertEqual(must_have.must_have_problems(facts(), text), ["goal"])
        self.assertTrue(must_have.veto(facts(), text))

    def test_a_missing_open_item_is_vetoed(self):
        text = GOOD.replace("Still to prove: D1 Retries proven; D2 Docs updated", "Still to prove: D1 Retries proven")
        self.assertEqual(must_have.must_have_problems(facts(), text), ["open item D2"])

    def test_a_missing_next_step_is_vetoed(self):
        text = "\n".join(l for l in GOOD.splitlines() if "Next:" not in l)
        self.assertEqual(must_have.must_have_problems(facts(), text), ["next step"])

    def test_a_missing_pending_approval_is_vetoed(self):
        text = GOOD.replace("R-20261218-abc123", "R-000000-000000")
        problems = must_have.must_have_problems(facts(), text)
        self.assertEqual(problems, ["authorization (pending approval R-20261218-abc123)"])
        self.assertTrue(must_have.veto(facts(), text))

    def test_the_approval_line_must_come_from_a_pending_request(self):
        # No pending approval: the brief passes without naming one, but a brief that says
        # something is waiting when nothing is does not fail the must-have check.
        bare = GOOD.replace("  Auth: approvals pending: R-20261218-abc123 (publish); contract in force.", "")
        self.assertEqual(must_have.must_have_problems(facts(pending_approvals=[]), bare), [])

    def test_a_contract_dispute_is_vetoed_unless_named(self):
        self.assertEqual(
            must_have.must_have_problems(facts(contract_dispute=True), GOOD),
            ["authorization (contract dispute)"],
        )
        with_dispute = GOOD + "\n  Auth: contract weakens the accepted terms (verify changed)"
        self.assertEqual(must_have.must_have_problems(facts(contract_dispute=True), with_dispute), [])

    def test_a_blocked_task_needs_its_reason_and_need(self):
        blocked = {"reason": "The vendor console needs a login", "need": "a sandbox API key"}
        facts_blocked = facts(state="blocked", blocked=blocked)
        self.assertEqual(
            must_have.must_have_problems(facts_blocked, GOOD), ["blocked reason and need"]
        )
        text = GOOD + "\n  Blocked: The vendor console needs a login — needs: a sandbox API key"
        self.assertEqual(must_have.must_have_problems(facts_blocked, text), [])

    def test_more_than_five_open_items_need_the_more_marker(self):
        many = [{"id": "D%d" % i, "text": "Item %d" % i, "status": "open"} for i in range(1, 7)]
        line = "  Still to prove: " + "; ".join("D%d Item %d" % (i, i) for i in range(1, 6))
        text = GOOD.replace("  Still to prove: D1 Retries proven; D2 Docs updated", line)
        self.assertEqual(
            must_have.must_have_problems(facts(dod=many), text), ["open items count (+1 more)"]
        )
        text_more = GOOD.replace(
            "  Still to prove: D1 Retries proven; D2 Docs updated", line + " (+1 more)"
        )
        self.assertEqual(must_have.must_have_problems(facts(dod=many), text_more), [])

    def test_no_acceptance_stated_is_a_must_have(self):
        facts_empty = facts(dod=[])
        text = "\n".join(l for l in GOOD.splitlines() if "Still to prove:" not in l)
        self.assertEqual(
            must_have.must_have_problems(facts_empty, text),
            ["open items (no acceptance stated yet)"],
        )
        self.assertEqual(must_have.must_have_problems(facts_empty, text + "\n  No acceptance stated yet"), [])

    def test_next_step_reads_the_first_line_under_next_steps(self):
        import tempfile
        with tempfile.TemporaryDirectory() as directory:
            path = os.path.join(directory, "HANDOFF.md")
            with open(path, "w", encoding="utf-8") as fh:
                fh.write(
                    "# Handoff\n\n## Next steps\n_Ordered. The first line is what whoever picks this up does next._\n\n- Write the failing assertion\n- Then the gate\n\n## Log\n"
                )
            self.assertEqual(must_have.next_step_from_handoff(path), "Write the failing assertion")
            with open(path, "w", encoding="utf-8") as fh:
                fh.write("# Handoff\n\n## Next steps\n_Ordered. The first line is what whoever picks this up does next._\n\n## Log\n")
            self.assertEqual(must_have.next_step_from_handoff(path), "")


if __name__ == "__main__":
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    runner = unittest.TextTestRunner(verbosity=1)
    result = runner.run(suite)
    total = result.testsRun
    failed = len(result.failures) + len(result.errors)
    print("rsi008 checker tests: %d/%d" % (total - failed, total))
    sys.exit(1 if failed else 0)
