"""Time sense: the mode a task is in follows the time left, read off a frozen clock."""
from __future__ import annotations

import datetime as dt
import unittest

from tests import support
from harness import clock, inbox, util

H = dt.timedelta(hours=1)
S = dt.timedelta(seconds=1)


def a_task(**fields) -> dict:
    task = {"id": "T-20260101-add-retry", "title": "Add retry", "created": "2026-01-01T00:00:00Z",
            "started": "2026-01-01T00:00:00Z", "deadline": None}
    task.update(fields)
    return task


class ModeTest(unittest.TestCase):
    def test_no_deadline_is_open(self):
        self.assertEqual(clock.mode_for(None), "open")

    def test_a_deadline_already_passed_is_overdue(self):
        self.assertEqual(clock.mode_for(-S), "overdue")
        self.assertEqual(clock.mode_for(-30 * H), "overdue")

    def test_up_to_one_hour_left_is_blitz(self):
        for left in (dt.timedelta(0), dt.timedelta(minutes=30), H):
            with self.subTest(left=left):
                self.assertEqual(clock.mode_for(left), "blitz")

    def test_more_than_an_hour_and_up_to_four_is_sprint(self):
        for left in (H + S, 4 * H):
            with self.subTest(left=left):
                self.assertEqual(clock.mode_for(left), "sprint")

    def test_more_than_four_hours_and_up_to_a_day_is_standard(self):
        for left in (4 * H + S, 24 * H):
            with self.subTest(left=left):
                self.assertEqual(clock.mode_for(left), "standard")

    def test_more_than_a_day_is_deep(self):
        for left in (24 * H + S, dt.timedelta(days=30)):
            with self.subTest(left=left):
                self.assertEqual(clock.mode_for(left), "deep")

    def test_every_mode_has_guidance_and_a_wait_budget(self):
        for mode in clock.MODES:
            with self.subTest(mode=mode):
                self.assertTrue(clock.GUIDANCE[mode])
                self.assertIn(mode, clock.WAIT_BUDGET)


class StatusTest(support.Sandbox):
    engineer = False

    def test_status_reads_the_frozen_clock(self):
        task = a_task(deadline="2026-01-01T06:00:00Z")
        with self.at("2026-01-01T03:00:00Z"):
            state = clock.status(task)
        self.assertEqual(state["now"], util.parse_iso("2026-01-01T03:00:00Z"))
        self.assertEqual(state["deadline"], util.parse_iso("2026-01-01T06:00:00Z"))
        self.assertEqual(state["remaining"], 3 * H)
        self.assertEqual(state["elapsed"], 3 * H)
        self.assertEqual(state["mode"], "sprint")

    def test_the_mode_changes_as_the_clock_moves_toward_the_deadline(self):
        task = a_task(created="2025-12-30T00:00:00Z", started="2025-12-30T00:00:00Z",
                      deadline="2026-01-02T00:00:00Z")
        expected = [("2025-12-31T00:00:00Z", "deep"), ("2026-01-01T00:00:00Z", "standard"),
                    ("2026-01-01T20:00:00Z", "sprint"), ("2026-01-01T23:00:00Z", "blitz"),
                    ("2026-01-02T00:00:00Z", "blitz"), ("2026-01-02T00:00:01Z", "overdue")]
        for now, mode in expected:
            with self.subTest(now=now), self.at(now):
                self.assertEqual(clock.status(task)["mode"], mode)

    def test_status_reports_the_share_of_the_time_budget_used(self):
        task = a_task(deadline="2026-01-01T04:00:00Z")
        with self.at("2026-01-01T01:00:00Z"):
            self.assertAlmostEqual(clock.status(task)["used"], 0.25)

    def test_the_budget_runs_from_creation_when_the_task_never_started(self):
        task = a_task(started=None, created="2026-01-01T00:00:00Z", deadline="2026-01-01T10:00:00Z")
        with self.at("2026-01-01T05:00:00Z"):
            state = clock.status(task)
        self.assertAlmostEqual(state["used"], 0.5)
        self.assertIsNone(state["elapsed"])

    def test_the_share_used_is_capped_long_after_the_deadline(self):
        task = a_task(deadline="2026-01-01T01:00:00Z")
        with self.at("2026-03-01T00:00:00Z"):
            self.assertEqual(clock.status(task)["used"], 9.99)

    def test_without_a_task_there_is_no_deadline(self):
        with self.at("2026-01-01T00:00:00Z"):
            state = clock.status(None)
        self.assertEqual(state["mode"], "open")
        self.assertIsNone(state["remaining"])
        self.assertEqual(state["now"], util.parse_iso("2026-01-01T00:00:00Z"))

    def test_a_task_without_a_deadline_is_open_but_counts_elapsed_time(self):
        with self.at("2026-01-01T02:30:00Z"):
            state = clock.status(a_task())
        self.assertEqual(state["mode"], "open")
        self.assertEqual(state["elapsed"], 2.5 * H)
        self.assertIsNone(state["used"])

    def test_an_explicit_moment_wins_over_the_clock(self):
        task = a_task(deadline="2026-01-01T06:00:00Z")
        with self.at("2026-01-01T00:00:00Z"):
            state = clock.status(task, util.parse_iso("2026-01-01T05:30:00Z"))
        self.assertEqual(state["remaining"], dt.timedelta(minutes=30))
        self.assertEqual(state["mode"], "blitz")

    def test_due_phrase_says_how_long_is_left_or_how_late_it_is(self):
        self.assertEqual(clock.due_phrase({"remaining": dt.timedelta(minutes=42)}), "due in 42m")
        self.assertEqual(clock.due_phrase({"remaining": dt.timedelta(days=2, hours=4)}), "due in 2d4h")
        self.assertEqual(clock.due_phrase({"remaining": -(H + dt.timedelta(minutes=5))}), "overdue by 1h5m")
        self.assertEqual(clock.due_phrase({"remaining": None}), "no deadline")

    def test_line_states_time_left_mode_and_share_used(self):
        task = a_task(deadline="2026-01-01T04:00:00Z")
        with self.at("2026-01-01T01:00:00Z"):
            self.assertEqual(clock.line(task), "due in 3h [sprint] · 25% of the time used")

    def test_line_for_an_overdue_task_says_how_late_and_drops_the_share(self):
        task = a_task(deadline="2026-01-01T04:00:00Z")
        with self.at("2026-01-01T04:10:00Z"):
            self.assertEqual(clock.line(task), "overdue by 10m [overdue]")

    def test_line_without_a_deadline_says_so(self):
        with self.at("2026-01-01T04:10:00Z"):
            self.assertEqual(clock.line(a_task()), "no deadline [open]")
            self.assertEqual(clock.line(None), "no deadline [open]")


class WaitBudgetTest(support.Sandbox):
    engineer = False

    def test_wait_budgets_shrink_as_the_deadline_nears(self):
        budget = clock.WAIT_BUDGET
        self.assertEqual(budget["overdue"], dt.timedelta(0))
        self.assertEqual(budget["blitz"], dt.timedelta(0))
        self.assertEqual(budget["sprint"], dt.timedelta(minutes=15))
        self.assertEqual(budget["standard"], 2 * H)
        self.assertEqual(budget["deep"], 8 * H)
        self.assertEqual(budget["open"], budget["standard"])

    def test_render_states_the_wait_budget_of_the_mode_in_hand(self):
        cases = [("2026-01-01T03:30:00Z", "blitz", "0m"), ("2026-01-01T01:00:00Z", "sprint", "15m"),
                 ("2025-12-31T12:00:00Z", "standard", "2h"), ("2025-12-29T00:00:00Z", "deep", "8h"),
                 ("2026-01-01T05:00:00Z", "overdue", "0m")]
        task = a_task(created="2025-12-28T00:00:00Z", started="2025-12-28T00:00:00Z",
                      deadline="2026-01-01T04:00:00Z")
        for now, mode, wait in cases:
            with self.subTest(mode=mode), self.at(now):
                text = clock.render(task)
                self.assertIn("Mode: %s — wait for a human at most %s " % (mode, wait), text)

    def test_render_lists_the_guidance_of_the_mode_unless_asked_not_to(self):
        task = a_task(deadline="2026-01-01T02:00:00Z")
        with self.at("2026-01-01T00:00:00Z"):
            text = clock.render(task)
            bare = clock.render(task, with_guidance=False)
        for advice in clock.GUIDANCE["sprint"]:
            self.assertIn("  - " + advice, text)
            self.assertNotIn(advice, bare)

    def test_render_names_the_task_its_due_time_and_elapsed_share(self):
        task = a_task(deadline="2026-01-01T04:00:00Z")
        with self.at("2026-01-01T01:00:00Z"):
            text = clock.render(task)
        self.assertIn("(2026-01-01T01:00:00Z)", text)
        self.assertIn("Task: T-20260101-add-retry — Add retry", text)
        self.assertIn("due in 3h", text)
        self.assertIn("Elapsed: 1h (25% of the time used)", text)

    def test_render_without_a_task_says_none_is_in_hand(self):
        with self.at("2026-01-01T00:00:00Z"):
            text = clock.render(None)
        self.assertIn("Task: none in hand", text)
        self.assertIn("Mode: open", text)


class PresenceTest(support.Sandbox):
    project = True

    def test_presence_is_unknown_before_the_human_has_spoken(self):
        self.assertEqual(clock.presence(self.project_object()), ("unknown", None))

    def test_presence_follows_the_time_since_the_human_last_spoke(self):
        project = self.project_object()
        with self.at("2026-01-01T00:00:00Z"):
            inbox.add(project, "please add retries", session="S1")
        for now, where in (("2026-01-01T00:15:00Z", "here"), ("2026-01-01T02:00:00Z", "recent"),
                           ("2026-01-01T02:00:01Z", "away")):
            with self.subTest(now=now), self.at(now):
                self.assertEqual(clock.presence(project)[0], where)

    def test_render_with_a_project_says_when_the_human_last_spoke(self):
        project = self.project_object()
        with self.at("2026-01-01T00:00:00Z"):
            inbox.add(project, "please add retries", session="S1")
        with self.at("2026-01-01T00:03:00Z"):
            text = clock.render(None, project)
        self.assertIn("Human: last spoke 3m ago (here)", text)


if __name__ == "__main__":
    unittest.main()
