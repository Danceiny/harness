#!/usr/bin/env python3
"""ATT-02 (#156) tests: decision windows, the policy switch, the replay and the IDV x ATT link.

Run: python3 -B experiments/att-02/tests/test_att02.py
Standard library only; no network, no notification, no approval, never the real home.
"""
from __future__ import annotations

from copy import deepcopy
from datetime import datetime, timedelta, timezone
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parent.parent
REPO = ROOT.parent.parent
sys.path.insert(0, str(ROOT))

import idv_bridge  # noqa: E402
import replay  # noqa: E402
import scheduler  # noqa: E402
import streams  # noqa: E402
from scheduler import BATCH, PER_ITEM, decisions  # noqa: E402
from streams import need  # noqa: E402
import sources  # noqa: E402  (experiments/att-01, on the path through scheduler)

NO_RESERVE = {"reserve_minutes": 0}


def queue(*events):
    return decisions.apply_events(decisions.empty_state(), list(events))


def planned(state, now, policy=BATCH, config=None):
    return [(n["type"], n["reason"], [i["request"] for i in n["items"]])
            for n in scheduler.plan(decisions.queue_rows(state), now, policy, config)]


def tree(path):
    return {str(p.relative_to(path)): (hashlib.sha256(p.read_bytes()).hexdigest(), p.stat().st_mtime_ns)
            for p in sorted(Path(path).rglob("*")) if p.is_file()}


def run(script, *args, env=None):
    return subprocess.run([sys.executable, "-B", str(ROOT / script)] + [str(a) for a in args],
                          capture_output=True, text=True, stdin=subprocess.DEVNULL, env=env)


class Scratch(unittest.TestCase):
    def setUp(self):
        self.scratch = Path(tempfile.mkdtemp(prefix="att02-"))
        self.addCleanup(shutil.rmtree, self.scratch, True)


class SchedulerTest(unittest.TestCase):
    def test_default_policy_is_the_original_one_notification_per_item(self):
        state = queue(need(5, "a"), need(5, "b"), need(5, "c", harm=True))
        self.assertEqual(scheduler.DEFAULT_POLICY, PER_ITEM)
        notices = scheduler.plan(decisions.queue_rows(state), 5)
        self.assertEqual([[i["request"] for i in n["items"]] for n in notices], [["c"], ["a"], ["b"]])

    def test_non_urgent_items_wait_for_the_window_and_share_one_digest(self):
        state = queue(need(5, "a"), need(50, "b", deadline=900))
        self.assertEqual(planned(state, 50), [])
        self.assertEqual(planned(state, 119), [])
        self.assertEqual(planned(state, 120), [("digest", "window", ["b", "a"])])

    def test_urgent_items_take_the_original_path_at_once(self):
        state = queue(need(5, "a"), need(6, "u", harm=True), need(6, "v", harm=True))
        self.assertEqual(planned(state, 6), [("item", "active_harm", ["u"]), ("item", "active_harm", ["v"])])

    def test_a_deadline_that_cannot_wait_is_escalated_early(self):
        for deadline, expected in ((179, [("item", "deadline", ["a"])]), (180, [])):
            state = queue(need(5, "a", deadline=deadline))
            self.assertEqual(planned(state, 5, config=NO_RESERVE), expected)

    def test_work_queued_ahead_brings_the_escalation_forward(self):
        alone = queue(need(5, "z", deadline=195))
        self.assertEqual(planned(alone, 5), [])
        crowded = queue(need(5, "z", deadline=195), need(5, "a", deadline=194))
        self.assertEqual(planned(crowded, 5), [("item", "deadline", ["z"])])

    def test_what_cannot_be_judged_is_never_held_back(self):
        plain = need(5, "a")
        del plain["at"]
        self.assertEqual(planned(queue(plain), 5), [("item", "unknown_arrival", ["a"])])
        self.assertEqual(planned(queue(need(5, "a", deadline="soon")), 5),
                         [("item", "unreadable_deadline", ["a"])])
        self.assertEqual(planned(queue(need(50, "a")), 5), [("item", "unknown_arrival", ["a"])])

    def test_a_missed_window_is_caught_up_after_a_restart(self):
        state = json.loads(json.dumps(queue(need(5, "a"))))
        self.assertEqual(planned(state, 137), [("digest", "window", ["a"])])

    def test_receipts_are_exact_and_a_new_revision_is_reminded_again(self):
        state = queue(need(5, "a"), need(6, "b"))
        notices = scheduler.plan(decisions.queue_rows(state), 120, BATCH)
        decisions.apply_events(state, scheduler.receipts(notices))
        state = json.loads(json.dumps(state))
        self.assertEqual(planned(state, 240), [])
        self.assertEqual(len(state["pending"]), 2)
        decisions.apply_events(state, [need(130, "a", revision=2)])
        self.assertEqual(planned(state, 240), [("digest", "window", ["a"])])

    def test_windows_never_exceed_the_budget(self):
        for budget in range(1, 12):
            config = scheduler.check_config({"budget_per_day": budget})
            windows = {scheduler.next_window(at, config) for at in range(1, 481)}
            self.assertEqual(len(windows), budget)
            self.assertEqual(max(windows), 480)
            self.assertTrue(all(scheduler.next_window(at, config) >= at for at in range(0, 2000)))
        for bad in (0, -1, True, 1.5):
            with self.assertRaises(ValueError):
                scheduler.check_config({"budget_per_day": bad})
        for bad in ({"typo": 1}, {"day_minutes": 1441}, {"day_start_minute": 1440}):
            with self.assertRaises(ValueError):
                scheduler.check_config(bad)

    def test_the_budget_holds_on_a_real_clock_around_the_clock(self):
        midnight = datetime(2026, 12, 24, tzinfo=timezone.utc)
        for start in (0, 540, 1200):                 # the last one runs past midnight
            config = {"day_start_minute": start}
            state, digests, held = decisions.empty_state(), [], {}
            for turn in range(6 * 24 * 5):           # five days, one new item every ten minutes
                minute = 10 * turn + 5
                now = (midnight + timedelta(minutes=minute)).strftime("%Y-%m-%dT%H:%M:%SZ")
                name = "i%04d" % turn
                scheduler.ingest(state, [{k: v for k, v in need(0, name).items() if k != "at"}], now)
                held[name] = minute
                notices = scheduler.plan(decisions.queue_rows(state), now, BATCH, config)
                self.assertTrue(all(n["type"] == "digest" for n in notices))
                for row in [i for n in notices for i in n["items"]]:
                    digests.append(minute)
                    self.assertLessEqual(minute - held.pop(row["request"]), 1440 - 480 + 120 + 10)
                    decisions.apply_events(state, [scheduler.answer(state, row)])
            days = {}
            for minute in set(digests):
                days.setdefault((minute - start) // 1440, []).append((minute - start) % 1440)
            for day in range(1, 4):                  # the whole days
                self.assertEqual(sorted(days[day]), [125, 245, 365, 485])

    def test_an_item_that_keeps_changing_is_not_put_off_window_after_window(self):
        # Polled at :05, :15, ...; its facts change once per window, never on a window.
        for policy, expected in ((PER_ITEM, 17), (BATCH, 8)):
            state, told, changed = decisions.empty_state(), [], None
            for now in range(5, 17 * 120, 10):
                event = dict(need(0, "a"), fingerprint=str((now - 5) // 120))
                del event["at"]
                changed = now if (now - 5) % 120 == 0 else changed
                scheduler.ingest(state, [event], now)
                notices = scheduler.plan(decisions.queue_rows(state), now, policy)
                decisions.apply_events(state, scheduler.receipts(notices))
                told += [now for _ in notices]
            self.assertEqual(len(told), expected)
            waits = [b - a for a, b in zip([5] + told, told)]
            self.assertLessEqual(max(waits), 240, policy)

    def test_the_arrival_is_kept_only_until_the_human_is_told(self):
        state = scheduler.ingest(decisions.empty_state(), [need(5, "a")], 5)
        scheduler.ingest(state, [need(100, "a", revision=2), need(110, "a", revision=3)], 110)
        self.assertEqual([(r["revision"], r["at"]) for r in state["pending"]], [(3, 5)])
        decisions.apply_events(state, scheduler.receipts(scheduler.plan(decisions.queue_rows(state), 125, BATCH)))
        scheduler.ingest(state, [need(130, "a", revision=4)], 130)
        self.assertEqual(state["pending"][0]["at"], 130)
        self.assertEqual(planned(state, 130), [])

    def test_a_withdrawn_item_raised_again_needs_a_higher_revision_to_be_reminded(self):
        def told_then_withdrawn():
            state = scheduler.ingest(decisions.empty_state(), [need(5, "a")], 5)
            decisions.apply_events(state, scheduler.receipts(scheduler.plan(decisions.queue_rows(state), 120, BATCH)))
            return decisions.apply_events(state, [dict(need(125, "a"), action="resolved")])

        state = scheduler.ingest(told_then_withdrawn(), [need(130, "a", revision=2)], 130)
        self.assertEqual(planned(state, 240), [("digest", "window", ["a"])])
        # The real adapter gets there by itself: it always says 1, its fingerprint bumps it.
        state = scheduler.ingest(told_then_withdrawn(), [dict(need(130, "a"), fingerprint="same")], 130)
        self.assertEqual(state["pending"][0]["revision"], 2)
        self.assertEqual(planned(state, 240), [("digest", "window", ["a"])])
        # The known limit: the same revision is pending but counts as already told.
        state = scheduler.ingest(told_then_withdrawn(), [need(130, "a")], 130)
        self.assertEqual((len(state["pending"]), planned(state, 240)), (1, []))

    def test_each_decision_is_answered_alone(self):
        state = queue(need(5, "a"), need(6, "b"))
        notice, = scheduler.plan(decisions.queue_rows(state), 120, BATCH)
        self.assertEqual(set(notice), {"type", "reason", "items"})
        self.assertTrue(all(i["owner"] and i["evidence"] and i["recommendation"] for i in notice["items"]))
        first, second = notice["items"]
        for refused in (notice, notice["items"], [first], dict(first, request=["a", "b"]),
                        dict(first, request="*"), dict(first, revision=9), dict(first, revision=True)):
            with self.assertRaises(ValueError):
                scheduler.answer(state, refused)
        decisions.apply_events(state, [scheduler.answer(state, first)])
        self.assertEqual([i["request"] for i in state["pending"]], [second["request"]])


class SwitchTest(Scratch):
    def test_one_step_returns_to_the_original_policy_and_releases_what_was_held(self):
        policy, path = self.scratch / "policy.json", self.scratch / "state.json"
        decisions.save_state(str(path), queue(need(5, "a"), need(6, "b")))

        def notices():
            out = run("scheduler.py", "plan", "--state", path, "--now", 10, "--policy-file", policy)
            self.assertEqual(out.returncode, 0, out.stderr)
            return [len(n["items"]) for n in json.loads(out.stdout)["notices"]]

        self.assertEqual(notices(), [1, 1])                       # no switch file: original
        self.assertEqual(run("scheduler.py", "policy", "--policy-file", policy, "--set", BATCH).stdout, "batch\n")
        before = path.read_bytes()
        self.assertEqual(notices(), [])
        self.assertEqual(path.read_bytes(), before)               # planning writes nothing
        self.assertEqual(run("scheduler.py", "policy", "--policy-file", policy, "--set", PER_ITEM).stdout,
                         "per_item\n")
        self.assertEqual(notices(), [1, 1])

    def test_an_unusable_switch_file_means_the_original_policy(self):
        path = self.scratch / "policy.json"
        for text in ("", "[]", "{}", '{"policy": "approve_all"}',
                     '{"policy": "batch", "config": {"budget_per_day": 0}}', '{"policy": "batch", "config": 3}'):
            path.write_text(text)
            self.assertEqual(scheduler.load_policy(path)[0], PER_ITEM, text)

    def test_rollback_is_one_command_back_to_per_item_and_held_items_are_released(self):
        policy, path = self.scratch / "policy.json", self.scratch / "state.json"
        decisions.save_state(str(path), queue(need(5, "a"), need(6, "b"), need(7, "c", harm=True)))
        self.assertEqual(run("scheduler.py", "policy", "--policy-file", policy, "--set", BATCH).stdout, "batch\n")

        def notices():
            out = run("scheduler.py", "plan", "--state", path, "--now", 10, "--policy-file", policy)
            self.assertEqual(out.returncode, 0, out.stderr)
            return [(n["type"], [i["request"] for i in n["items"]])
                    for n in json.loads(out.stdout)["notices"]]

        self.assertEqual(notices(), [("item", ["c"])])           # a and b wait for the window
        out = run("scheduler.py", "policy", "--policy-file", policy, "--rollback")
        self.assertEqual((out.returncode, out.stdout), (0, "per_item\n"))
        self.assertEqual(scheduler.load_policy(policy), (PER_ITEM, scheduler.DEFAULT_CONFIG))
        self.assertEqual(notices(), [("item", ["c"]), ("item", ["a"]), ("item", ["b"])])
        # Already on the original policy: a second rollback writes nothing.
        before = policy.read_bytes()
        self.assertEqual(run("scheduler.py", "policy", "--policy-file", policy, "--rollback").stdout,
                         "per_item\n")
        self.assertEqual(policy.read_bytes(), before)
        # No switch file at all: already the original policy, and no file is created.
        missing = self.scratch / "never.json"
        self.assertEqual(scheduler.rollback(str(missing)), PER_ITEM)
        self.assertFalse(missing.exists())
        # A damaged switch file is read as the original policy, and rolled back to it cleanly.
        broken = self.scratch / "broken.json"
        broken.write_text('{"policy": "batch", "config": {"budget_per_day": 0}}')
        self.assertEqual(run("scheduler.py", "policy", "--policy-file", broken, "--rollback").stdout,
                         "per_item\n")
        self.assertEqual(json.loads(broken.read_text())["policy"], PER_ITEM)
        # --rollback and --set cannot be combined.
        self.assertNotEqual(run("scheduler.py", "policy", "--policy-file", policy,
                                "--set", BATCH, "--rollback").returncode, 0)


class ReplayTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rules = replay.protocol()
        cls.result = replay.run()

    def simulate(self, events, policy, **human):
        return replay.simulate(events, policy, self.rules["scheduler"],
                               dict(self.rules["human_model"], **human))

    def test_the_workload_is_the_one_pinned_before_the_run(self):
        self.assertEqual(streams.digest(), self.rules["workload_sha256"])
        self.assertEqual(self.rules["target"]["interruption_reduction_percent"], 30)
        self.assertEqual(self.rules["target"]["newly_missed_max"], 0)
        self.assertEqual(self.rules["target"]["newly_omitted_max"], 0)

    def test_the_committed_results_are_what_the_replay_prints(self):
        committed = json.loads(replay.RESULTS.read_text(encoding="utf-8"))
        self.assertEqual(committed, json.loads(json.dumps(self.result)))
        self.assertTrue(committed["modelled_not_measured"])

    def test_zero_tolerance_fails_out_of_sample_and_the_results_say_so(self):
        committed = json.loads(replay.HOLDOUT.read_text(encoding="utf-8"))
        self.assertEqual(committed["seeds"], list(replay.HOLDOUT_SEEDS))
        self.assertFalse(committed["as_generated"]["zero_tolerance_met"])
        failed = [day["seed"] for day in committed["as_generated"]["failed_days"]]
        self.assertEqual(failed[:2], [133, 2075])
        for seed in failed:                          # recomputed; the full scan takes minutes
            again = replay.holdout(seed, seed)
            self.assertEqual(again["as_generated"]["failed_days"],
                             [d for d in committed["as_generated"]["failed_days"] if d["seed"] == seed])
            self.assertTrue(again["raised_again_with_higher_revision"]["zero_tolerance_met"], seed)

    def test_a_hand_computed_stream(self):
        events = [need(5, "a"), need(6, "b"), need(7, "c", harm=True)]
        one = self.simulate(events, PER_ITEM)       # told at 5, 6, 7; starts at 10: c, a, b
        self.assertEqual((one["interruptions"], one["sessions"], one["handling_minutes"]), (3, 1, 22))
        self.assertEqual(one["urgent_latency"], [3])
        two = self.simulate(events, BATCH)          # c at 7; a digest of a and b at 120
        self.assertEqual((two["interruptions"], two["sessions"], two["handling_minutes"]), (2, 2, 34))
        self.assertEqual(two["urgent_latency"], [5])

    def test_the_replay_can_see_an_overdue_item(self):
        events = [need(5, "a", deadline=8)]
        self.assertEqual(self.simulate(events, PER_ITEM)["missed_deadlines"], ["a"])
        self.assertEqual(self.simulate(events, PER_ITEM, reaction_minutes=0,
                                       decision_minutes={"approval": 3})["missed_deadlines"], [])

    def test_urgent_items_are_notified_the_minute_they_arrive_in_every_stream(self):
        for name, events in streams.all_streams().items():
            run_ = self.simulate(events, BATCH)
            self.assertEqual(run_["urgent_unserved"], 0, name)
            state = decisions.empty_state()
            for event in events:
                decisions.apply_events(state, [event])
                notices = scheduler.plan(decisions.queue_rows(state), event["at"], BATCH, self.rules["scheduler"])
                sent = {i["request"] for n in notices if n["type"] == "item" for i in n["items"]}
                due = {r["request"] for r in decisions.queue_rows(state) if r["reminder_due"] and r["active_harm"]}
                self.assertLessEqual(due, sent, name)
                decisions.apply_events(state, scheduler.receipts(notices))

    def test_streams_with_nothing_to_merge_show_no_gain(self):
        for name in ("all_urgent", "sparse", "deadline_between_windows"):
            row = self.result["streams"][name]
            self.assertEqual(row["interruptions_reduction_percent"], 0, name)

    def test_the_gate_falls_back_when_the_target_or_safety_fails(self):
        table, target = deepcopy(self.result["streams"]), self.rules["target"]
        table["mixed_day"]["interruptions_reduction_percent"] = 29.9
        self.assertEqual(replay.gate(table, target)["recommended_policy"], PER_ITEM)
        for what in ("newly_missed", "newly_omitted"):
            table = deepcopy(self.result["streams"])
            table["sparse"][what] = 1
            self.assertEqual(replay.gate(table, target)["recommended_policy"], PER_ITEM)

    def test_the_settings_that_break_the_safety_rule_stay_in_the_results(self):
        broken = {(row["setting"], row["value"]) for row in self.result["sensitivity"] if not row["met"]}
        self.assertEqual(broken, {("reaction_minutes", 30), ("budget_per_day", 8), ("reserve_minutes", 0)})

    def test_the_replay_summary_is_the_pinned_target_and_nothing_is_newly_missed(self):
        summary = replay.summary(self.result)
        self.assertEqual(summary["scenarios"], 6)
        self.assertEqual(summary["reduction"], 50.3)
        self.assertEqual(summary["missed"], 0)
        self.assertEqual(summary["urgent_latency_s"], 1920)          # 32 modelled minutes
        self.assertEqual(summary["urgent_latency_per_item_s"], 1740)  # 29 modelled minutes
        self.assertEqual(summary["urgent_latency_mean_s"], 288)       # 4.8 modelled minutes
        self.assertEqual(summary["urgent_latency_mean_per_item_s"], 246)
        self.assertEqual(summary["handling_minutes_reduction"], 15.3)
        self.assertTrue(summary["verdict_met"])
        self.assertEqual(summary["recommended_policy"], BATCH)
        # The summary is what `replay.py --json` prints.
        out = run("replay.py", "--json")
        self.assertEqual((out.returncode, json.loads(out.stdout)), (0, summary))

    def test_rollback_restores_per_item_with_the_same_metrics_as_the_original_policy(self):
        check = replay.rollback_check()
        self.assertTrue(check["ok"], check)
        self.assertEqual(check["policy_before"], PER_ITEM)
        self.assertEqual(check["policy_batched"], BATCH)
        self.assertEqual(check["policy_after_rollback"], PER_ITEM)
        self.assertEqual(check["before"], check["after_rollback"])
        self.assertTrue(check["matches_original_policy"])
        self.assertTrue(check["matches_replay"])
        # Same streams, same human model: per_item totals are the replay's per_item totals.
        table = self.result["streams"]
        self.assertEqual(check["before"], replay.table_totals(table, PER_ITEM))
        self.assertEqual(check["batched"], replay.table_totals(table, BATCH))
        self.assertEqual((check["before"]["interruptions"], check["batched"]["interruptions"],
                          check["after_rollback"]["interruptions"]), (555, 303, 555))
        self.assertEqual((check["before"]["missed_deadlines"], check["batched"]["missed_deadlines"],
                          check["after_rollback"]["missed_deadlines"]), (0, 0, 0))
        self.assertEqual(check["held_under_batch"], 0)
        self.assertEqual(check["released_after_rollback"], ["item", "item"])
        self.assertTrue(check["missing_switch_stays_original"])
        out = run("replay.py", "--rollback")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertEqual(json.loads(out.stdout), check)


class IdvTest(Scratch):
    """wrong version -> one reminder -> restart -> an old quote -> a re-verified new quote."""

    @classmethod
    def setUpClass(cls):
        from fixture import sample
        cls.wrong, cls.right = sample(False), sample(True)

    def setUp(self):
        super().setUp()
        claim = self.right
        self.manifest = idv_bridge.pilot.build_manifest(claim["task"], claim["environment"], claim["targets"], 900)
        (self.scratch / "manifest.json").write_text(json.dumps(self.manifest))

    @staticmethod
    def claim(source, **at):
        """`source` with its observations taken at the given second."""
        claim = deepcopy(source)
        for row in claim["observations"]:
            row["at"] = at[row["id"]]
        return claim

    def step(self, claim, now, clock, policy):
        """One poll in a new interpreter: every step is a restart."""
        (self.scratch / "claim.json").write_text(json.dumps(claim))
        (self.scratch / "policy.json").write_text(json.dumps({"policy": policy}))
        out = run("idv_bridge.py", "step", "--state", self.scratch / policy / "state.json",
                  "--claim", self.scratch / "claim.json", "--manifest", self.scratch / "manifest.json",
                  "--now", now, "--clock", clock, "--policy-file", self.scratch / "policy.json")
        self.assertEqual(out.returncode, 0, out.stderr)
        return json.loads(out.stdout)

    def test_wrong_version_one_reminder_restart_old_quote_then_reverified(self):
        item = "delivery:quote-1"
        before = tree(REPO / "experiments" / "idv")
        for policy, told_at in ((PER_ITEM, 10), (BATCH, 120)):
            with self.subTest(policy=policy):
                reminders = []

                def step(claim, now, clock):
                    seen = self.step(claim, now, clock, policy)
                    reminders.extend([clock] + r for r in seen["reminders"])
                    return seen["result"], seen["pending"]

                wrong = self.claim(self.wrong, web=1000, api=1000, quote=1000)
                self.assertEqual(step(wrong, 1000, 10), ("fail", [[item, 1, ["api", "quote"]]]))
                step(wrong, 1010, 120)
                self.assertEqual(reminders, [[told_at, item, 1]])
                step(wrong, 1020, 240)                                    # restarts, later windows
                # The API is redeployed, but the 200 on file was computed on the old API.
                old_quote = self.claim(self.right, web=1100, api=1100, quote=1000)
                old_quote["observations"][2] = deepcopy(wrong["observations"][2])
                self.assertEqual(old_quote["observations"][2]["value"], 200)
                self.assertEqual(step(old_quote, 1110, 250), ("fail", [[item, 1, ["quote"]]]))
                # A complete, once valid claim from before the failure passes evaluate(); not here.
                earlier = self.claim(self.right, web=990, api=990, quote=990)
                self.assertEqual(step(earlier, 1120, 360), ("pass", [[item, 1, ["quote"]]]))
                # Only the quote is observed again, on the redeployed API.
                fresh = self.claim(self.right, web=1100, api=1100, quote=1200)
                self.assertEqual(step(fresh, 1200, 370), ("pass", []))
                self.assertEqual(step(fresh, 1210, 480), ("pass", []))
                self.assertEqual(reminders, [[told_at, item, 1]])
                # The same failure coming back is a new decision, reminded once more.
                again = self.claim(self.wrong, web=1300, api=1300, quote=1300)
                self.assertEqual(step(again, 1300, 480), ("fail", [[item, 2, ["api", "quote"]]]))
                self.assertEqual(reminders[1:], [[480, item, 2]])
        self.assertEqual(before, tree(REPO / "experiments" / "idv"))

    def poll(self, state, claim, now, manifest=None):
        report, events = idv_bridge.poll(state, claim, idv_bridge.pilot.CONTRACT,
                                         manifest or self.manifest, now, 10)
        decisions.apply_events(state, events)
        return report["result"]

    def test_a_pass_for_another_target_or_a_report_without_observations_does_not_resolve(self):
        state = decisions.empty_state()
        self.poll(state, self.claim(self.wrong, web=1000, api=1000, quote=1000), 1000)
        other = dict(self.manifest, pinned_at=1050)
        fresh = self.claim(self.right, web=1100, api=1100, quote=1100)
        self.assertEqual(self.poll(state, fresh, 1100, other), "pass")
        self.assertEqual(len(state["pending"]), 1)
        # recheck_only() refuses bare values; its pass carries no observations to judge here.
        report = idv_bridge.poll(decisions.empty_state(), self.claim(self.wrong, web=1000, api=1000, quote=1000),
                                 idv_bridge.pilot.CONTRACT, self.manifest, 1000, 10)[0]
        fixed = {"api": self.manifest["targets"]["api"], "quote": 200}
        pilot = idv_bridge.pilot
        pins = (pilot.digest(pilot.CONTRACT), pilot.digest(self.manifest))
        bare = pilot.recheck_only(report, fixed, pilot.CONTRACT, pins, 1100, self.manifest)
        self.assertEqual(bare["result"], "insufficient")
        shortcut = pilot.recheck_only(report, fresh, pilot.CONTRACT, pins, 1100, self.manifest)
        self.assertEqual(shortcut["result"], "pass")
        self.assertEqual(self.poll(state, shortcut, 1100), "insufficient")
        self.assertEqual(len(state["pending"]), 1)

    def test_a_problem_that_grows_is_a_new_revision_and_no_contract_is_no_item(self):
        state = decisions.empty_state()
        quote_only = self.claim(self.right, web=1000, api=1000, quote=1000)
        quote_only["observations"][2]["value"] = 201
        self.assertEqual(self.poll(state, quote_only, 1000), "fail")
        decisions.apply_events(state, scheduler.receipts(scheduler.plan(decisions.queue_rows(state), 10)))
        self.assertEqual(self.poll(state, self.claim(self.wrong, web=1010, api=1010, quote=1010), 1010), "fail")
        row, = decisions.queue_rows(state)
        self.assertEqual((row["revision"], row["reminder_due"], row["recheck"]), (2, True, ["api", "quote"]))
        self.assertIn("交付验收单", row["summary_zh"])
        self.assertEqual(idv_bridge.poll(state, {}, None, None, 0, 0), ({"result": "unevaluated"}, []))


    def test_a_check_without_a_usable_observation_is_not_resolved_by_an_older_one(self):
        def drop(claim):
            claim["observations"].pop()

        def distrust(claim):
            claim["observations"][2].update(actor="builder", at=1)

        def distrust_behind_a_failed_api(claim):
            claim["observations"] = deepcopy(self.claim(self.wrong, web=1000, api=1000, quote=1)["observations"])
            claim["observations"][2]["actor"] = "builder"

        for damage in (drop, distrust, distrust_behind_a_failed_api):
            with self.subTest(damage=damage.__name__):
                state = decisions.empty_state()
                bad = self.claim(self.right, web=1000, api=1000, quote=1000)
                damage(bad)
                self.assertNotEqual(self.poll(state, bad, 1000), "pass")
                older = self.claim(self.right, web=1010, api=1010, quote=990)
                self.assertEqual(self.poll(state, older, 1020), "pass")
                self.assertEqual(len(state["pending"]), 1)
                newer = self.claim(self.right, web=1010, api=1010, quote=1015)
                self.assertEqual(self.poll(state, newer, 1020), "pass")
                self.assertEqual(state["pending"], [])


class RealBinaryTest(Scratch):
    def test_real_harness_decisions_are_scheduled_without_touching_its_home(self):
        binary = os.environ.get("HARNESS_BIN") or str(REPO / "target" / "debug" / "harness")
        if not os.access(binary, os.X_OK):
            self.skipTest("harness binary not built; set HARNESS_BIN")
        home, hh, project = (self.scratch / name for name in ("home", "harness-home", "project"))
        for path in (home, hh, project):
            path.mkdir()
        now = "2026-12-23T16:10:00Z"
        env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "HARNESS_HOME": str(hh), "TZ": "UTC",
               "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull, "HARNESS_NOW": now}

        def harness(*args):
            out = subprocess.run([binary] + list(args), cwd=project, env=env, capture_output=True,
                                 text=True, stdin=subprocess.DEVNULL)
            self.assertEqual(out.returncode, 0, out.stdout + out.stderr)
            return out.stdout

        harness("setup", "--name", "ATT Tester", "--role", "engineer")
        harness("init", "--id", "att02-demo", "--verify", "true")
        for title, due in (("Close to its deadline", "1h"), ("Plenty of time", "3d")):
            harness("task", "new", title, "--due", due, "--dod", "it is decided")
        for task in json.loads(harness("task", "list", "--json")):
            # A blocked task names the step whoever takes it up starts with (A5).
            harness("checkpoint", "-t", task["id"], "-m", "noted", "--next", "apply the choice")
            harness("task", "block", "-t", task["id"], "--reason", "needs a choice",
                    "--need", "a human", "--recommend", "choose")
        before = tree(hh)
        found = sources.read_harness_events(binary, str(project), str(hh), now, home=str(home))
        self.assertEqual(found["problems"], [])
        blockers = [e for e in found["events"] if e["kind"] == "blocker"]
        self.assertEqual(len(blockers), 2)
        state = scheduler.ingest(decisions.empty_state(), blockers, now)
        rows = decisions.queue_rows(state)
        self.assertEqual([len(n["items"]) for n in scheduler.plan(rows, now)], [1, 1])
        config = {"day_start_minute": 540}           # windows at 11:00, 13:00, 15:00 and 17:00 UTC
        early, = scheduler.plan(rows, now, BATCH, config)
        self.assertEqual((early["type"], early["reason"]), ("item", "deadline"))
        self.assertIn("close-to-its-deadline", early["items"][0]["task"])
        decisions.apply_events(state, scheduler.receipts([early]))
        later, = scheduler.plan(decisions.queue_rows(state), "2026-12-23T19:00:00Z", BATCH, config)
        self.assertEqual(later["type"], "digest")
        self.assertIn("plenty-of-time", later["items"][0]["task"])
        self.assertEqual(before, tree(hh))


class Lines(unittest.TextTestResult):
    def addSuccess(self, test):
        super().addSuccess(test)
        print("ok - %s" % test.id().split(".")[-1])

    def addSkip(self, test, reason):
        super().addSkip(test, reason)
        print("skip - %s: %s" % (test.id().split(".")[-1], reason))


def main():
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    result = unittest.TextTestRunner(resultclass=Lines, verbosity=0).run(suite)
    bad = len({test.id().split(" ")[0] for test, _ in result.failures + result.errors})
    ran = result.testsRun - len(result.skipped)
    print("att02 tests: %d/%d passed%s" % (
        ran - bad, ran, " (%d skipped)" % len(result.skipped) if result.skipped else ""))
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
