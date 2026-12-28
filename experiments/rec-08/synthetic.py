#!/usr/bin/env python3
"""REC-08 (#503): the counterexamples, as data.

Every scenario is a sequence of observations fed to one `Watch`, each with the moment it is
observed at and what a reader of the protocol expects there. All of it is synthetic: a fixed
clock starting at 2026-12-01T00:00:00Z, no real pid, no real executor, no real work item.

The expectations are written from protocol.json, not copied from a run. A scenario that fails
is a finding about the classifier, the watchdog or the protocol, fixed in its own place.
"""
from __future__ import annotations

from datetime import timedelta

import liveness as lv

T0 = lv.parse_time("2026-12-01T00:00:00Z")
WORK_ITEM = "rec08#demo"


def at(minutes: float = 0.0, seconds: float = 0.0, hours: float = 0.0) -> str:
    return lv.fmt_time(T0 + timedelta(hours=hours, minutes=minutes, seconds=seconds))


def sig(generation: int = 1, work_item: str = WORK_ITEM, **fields) -> dict:
    """One observation. Unstated boolean signals stay unknown (None), not false."""
    record = {
        "schema": lv.SIGNAL_SCHEMA,
        "work_item": work_item,
        "generation": generation,
        "run": "run-%d" % generation,
        "started_at": at(0),
        "pid_alive": None,
        "exit_confirmed": None,
        "exit_code": None,
        "result_is_error": None,
        "error_reported": False,
        "delivered": False,
        "checks_passed": None,
        "tool_calls": 0,
        "lane_standing": "",
        "explicit_stop": False,
    }
    record.update(fields)
    return record


def step_at(minutes=0.0, seconds=0.0, hours=0.0) -> str:
    return at(minutes=minutes, seconds=seconds, hours=hours)


SCENARIOS: list[dict] = [
    # --- the four kinds, plus running -----------------------------------------------------------
    {
        "name": "checks_passed_is_a_normal_completion",
        "why": "The process ended, its exit code is 0 and the checks on the final tree passed: "
               "delivered proves completion; the item closes and nothing is taken over.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=0, checks_passed=True),
             "expect": {"state": "completed", "reason": "delivery_proven", "action": "completed",
                        "event_kinds": ["completed"], "writable": [], "total_alerts": 0,
                        "total_takeovers": 0}},
        ],
    },
    {
        "name": "tool_calls_alone_are_not_delivery",
        "why": "500 tool calls and exit 0 without a passed check, a delivery record or a done "
               "lane is not completion: it is process_dead/ended_without_delivery, alerted, "
               "then handed over after the backoff.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=0, tool_calls=500,
                delivered=False, checks_passed=None),
             "expect": {"state": "process_dead", "reason": "ended_without_delivery",
                        "action": "alerted_wait_backoff", "event_kinds": ["alert"],
                        "writable": [], "pending_due_at": at(minutes=60, seconds=30),
                        "total_alerts": 1, "total_takeovers": 0}},
            {"at": at(minutes=60, seconds=31), "tick": True,
             "expect": {"action": "take_over", "event_kinds": ["takeover"], "writable": [2],
                        "active_generation": 2, "total_takeovers": 1}},
        ],
    },
    {
        "name": "failed_checks_void_a_delivery_claim",
        "why": "A worker that says it delivered while the checks failed has not delivered: "
               "checks_passed false voids delivered and a done lane standing both.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=0, delivered=True,
                checks_passed=False, lane_standing="done"),
             "expect": {"state": "process_dead", "reason": "ended_without_delivery",
                        "action": "alerted_wait_backoff", "event_kinds": ["alert"],
                        "total_alerts": 1}},
        ],
    },
    {
        "name": "a_done_lane_standing_proves_delivery",
        "why": "A lane whose record stands done counts as delivery proof even without a separate "
               "delivered flag; the lane's word is a record, the worker's count is not.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=0, lane_standing="done",
                checks_passed=None, delivered=False),
             "expect": {"state": "completed", "reason": "delivery_proven", "action": "completed",
                        "event_kinds": ["completed"], "writable": [], "total_alerts": 0}},
        ],
    },
    {
        "name": "a_lane_not_done_is_not_delivery",
        "why": "A lane standing 'not done', even with exit code 0, is a lost execution: it is "
               "alerted and taken over after its exit is confirmed.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=0,
                lane_standing="not done", checks_passed=None, delivered=False),
             "expect": {"state": "process_dead", "reason": "ended_without_delivery",
                        "action": "alerted_wait_backoff", "total_alerts": 1}},
        ],
    },
    {
        "name": "claude_result_is_error_wins_over_delivery",
        "why": "Claude Code's result.is_error true is an explicit error even when a delivery "
               "claim and a passed check accompany it: alert first, escalate to a human, never "
               "start a second writer over disputed delivery.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=0, result_is_error=True,
                delivered=True, checks_passed=True),
             "expect": {"state": "explicit_error", "reason": "result_is_error",
                        "action": "escalated", "event_kinds": ["alert", "escalation"],
                        "escalation_reasons": ["delivered_with_error"], "writable": [],
                        "total_alerts": 1, "total_takeovers": 0}},
        ],
    },
    {
        "name": "claude_result_is_error_with_zero_exit_is_explicit_error",
        "why": "result.is_error true with exit 0 is still an error: the exit status alone is "
               "not the whole truth about a Claude Code run.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=0, result_is_error=True),
             "expect": {"state": "explicit_error", "reason": "result_is_error",
                        "action": "alerted_wait_backoff", "event_kinds": ["alert"],
                        "total_alerts": 1,
                        "pending_due_at": at(minutes=60, seconds=30)}},
            {"at": at(minutes=60, seconds=31), "tick": True,
             "expect": {"action": "take_over", "writable": [2], "active_generation": 2}},
        ],
    },
    {
        "name": "a_non_zero_exit_is_an_explicit_error",
        "why": "A non-zero exit status is an explicit error: alerted, and taken over once the "
               "process is confirmed gone.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=2, tool_calls=12),
             "expect": {"state": "explicit_error", "reason": "non_zero_exit",
                        "action": "alerted_wait_backoff", "total_alerts": 1}},
        ],
    },
    {
        "name": "an_error_report_is_an_explicit_error",
        "why": "An error record from another source is an explicit error even with no exit "
               "status; the process is still alive, so it is escalated, never preempted.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=True, error_reported=True, last_progress_at=at(minutes=59)),
             "expect": {"state": "explicit_error", "reason": "error_reported",
                        "action": "escalated", "event_kinds": ["alert", "escalation"],
                        "escalation_reasons": ["process_still_alive"], "writable": [1],
                        "total_takeovers": 0}},
        ],
    },
    {
        "name": "exit_zero_without_delivery_is_lost_work",
        "why": "Exiting 0 proves nothing about delivery: no passed check, no delivery record "
               "and no done lane is process_dead/ended_without_delivery.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=0, delivered=False,
                checks_passed=None, lane_standing=""),
             "expect": {"state": "process_dead", "reason": "ended_without_delivery",
                        "action": "alerted_wait_backoff", "total_alerts": 1}},
        ],
    },
    {
        "name": "a_signalled_process_without_exit_code_is_process_dead",
        "why": "A process killed by a signal has no exit code but is confirmed gone: "
               "process_dead/process_gone, alerted and taken over after the backoff.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=None),
             "expect": {"state": "process_dead", "reason": "process_gone",
                        "action": "alerted_wait_backoff", "total_alerts": 1}},
        ],
    },
    {
        "name": "an_interrupted_lane_is_process_dead",
        "why": "The lane record standing interrupted says its process is gone even when the "
               "host passed no pid check and no exit status: process_dead.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=None, exit_confirmed=None, exit_code=None,
                lane_standing="interrupted"),
             "expect": {"state": "process_dead", "reason": "process_gone",
                        "action": "alerted_wait_backoff", "total_alerts": 1}},
        ],
    },
    {
        "name": "silence_past_the_stall_window_is_no_progress",
        "why": "The process is alive and nothing progressed for 50 minutes with a 30 minute "
               "stall threshold: no_progress, alerted; a live pid is never preempted, so the "
               "decision is an escalation.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=True, started_at=at(0), last_progress_at=at(minutes=10)),
             "expect": {"state": "no_progress", "reason": "silent_past_stall",
                        "action": "escalated", "event_kinds": ["alert", "escalation"],
                        "escalation_reasons": ["process_still_alive"], "writable": [1],
                        "total_takeovers": 0, "silence_seconds": 3000}},
        ],
    },
    {
        "name": "progress_within_the_stall_window_is_running",
        "why": "Progress 10 minutes ago with a 30 minute threshold is running: no alert, and "
               "the generation may write.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=True, started_at=at(0), last_progress_at=at(minutes=50)),
             "expect": {"state": "running", "reason": "progress_within_stall",
                        "action": "running", "event_kinds": [], "writable": [1],
                        "total_alerts": 0, "silence_seconds": 600}},
        ],
    },
    {
        "name": "lane_updated_is_the_reference_without_last_progress",
        "why": "When no progress timestamp exists the lane record's updated time measures "
               "silence: updated 10 minutes ago is running.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=True, started_at=at(0), last_progress_at=None,
                lane_updated_at=at(minutes=50)),
             "expect": {"state": "running", "reason": "progress_within_stall",
                        "action": "running", "event_kinds": [], "writable": [1],
                        "silence_reference": "lane_updated_at", "silence_seconds": 600}},
        ],
    },
    {
        "name": "started_at_is_the_last_silence_reference",
        "why": "With neither progress nor a lane record, the start time is the reference: 31 "
               "silent minutes since start is no_progress.",
        "steps": [
            {"at": at(minutes=31), "signal": sig(
                pid_alive=True, started_at=at(0), last_progress_at=None, lane_updated_at=None),
             "expect": {"state": "no_progress", "reason": "silent_past_stall",
                        "action": "escalated", "escalation_reasons": ["process_still_alive"],
                        "silence_reference": "started_at", "silence_seconds": 1860}},
        ],
    },
    {
        "name": "no_reference_time_stays_running",
        "why": "A live process with no timestamp at all has no silence measured against it: "
               "running, not killed on a guess.",
        "steps": [
            {"at": at(minutes=600), "signal": sig(
                pid_alive=True, started_at=None, last_progress_at=None, lane_updated_at=None),
             "expect": {"state": "running", "reason": "no_reference_time",
                        "action": "running", "event_kinds": [], "writable": [1],
                        "silence_seconds": None}},
        ],
    },
    {
        "name": "a_live_pid_overrides_a_confirmed_exit",
        "why": "A host that reports pid_alive true alongside exit_confirmed true is believed "
               "about the live pid: never preempt; escalate process_still_alive.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=True, exit_confirmed=True, exit_code=1),
             "expect": {"state": "explicit_error", "reason": "non_zero_exit",
                        "action": "escalated", "escalation_reasons": ["process_still_alive"],
                        "writable": [1], "total_takeovers": 0}},
        ],
    },
    # --- alerts, takeover, backoff, dedup, budget, stop -----------------------------------------
    {
        "name": "a_lost_executor_alerts_first_then_waits_backoff",
        "why": "A lost executor alerts first; the takeover is due only after backoff_base; the "
               "carried record names the previous generation; only the new generation writes.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=1,
                last_progress_at=at(minutes=58), tool_calls=7),
             "expect": {"state": "explicit_error", "reason": "non_zero_exit",
                        "action": "alerted_wait_backoff",
                        "event_kinds": ["alert"], "writable": [],
                        "pending_due_at": at(minutes=60, seconds=30),
                        "total_alerts": 1, "total_takeovers": 0}},
            {"at": at(minutes=60, seconds=10), "tick": True,
             "expect": {"action": "wait_backoff", "event_kinds": [], "writable": [],
                        "total_takeovers": 0}},
            {"at": at(minutes=60, seconds=30), "tick": True,
             "expect": {"action": "take_over", "event_kinds": ["takeover"], "writable": [2],
                        "active_generation": 2, "total_takeovers": 1,
                        "carried": {"generation": 1, "state": "explicit_error",
                                    "reason": "non_zero_exit", "exit_code": 1,
                                    "tool_calls": 7, "delivered": False}}},
        ],
    },
    {
        "name": "backoff_grows_with_each_generation",
        "why": "Backoff is base * factor^(generation-1): 30s for generation 1, 60s for "
               "generation 2; the third generation waits its full 60s.",
        "steps": [
            {"at": at(minutes=0), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "alerted_wait_backoff", "pending_due_at": at(seconds=30),
                        "total_alerts": 1}},
            {"at": at(seconds=30), "tick": True,
             "expect": {"action": "take_over", "writable": [2], "active_generation": 2}},
            {"at": at(minutes=1), "signal": sig(
                generation=2, pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "alerted_wait_backoff",
                        "pending_due_at": at(minutes=1, seconds=60),
                        "total_alerts": 2, "total_takeovers": 1}},
            {"at": at(minutes=1, seconds=59), "tick": True,
             "expect": {"action": "wait_backoff", "total_takeovers": 1}},
            {"at": at(minutes=2), "tick": True,
             "expect": {"action": "take_over", "writable": [3], "active_generation": 3,
                        "total_takeovers": 2}},
        ],
    },
    {
        "name": "the_second_failure_is_a_new_failure",
        "why": "A failure of generation 2 is a different execution instance: its own alert "
               "key, its own alert, its own takeover; generation 1's alert is not reused.",
        "steps": [
            {"at": at(minutes=0), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "alerted_wait_backoff", "total_alerts": 1}},
            {"at": at(seconds=30), "tick": True,
             "expect": {"action": "take_over", "active_generation": 2}},
            {"at": at(seconds=40), "signal": sig(
                generation=2, pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "alerted_wait_backoff",
                        "event_kinds": ["alert"], "total_alerts": 2,
                        "alert_keys": ["alert:rec08#demo:g1", "alert:rec08#demo:g2"]}},
        ],
    },
    {
        "name": "the_same_failure_alerts_only_once",
        "why": "Three observations of the same lost generation produce one alert; the repeats "
               "are suppressed as duplicate_failure and do not move the pending due time.",
        "steps": [
            {"at": at(minutes=0), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "alerted_wait_backoff",
                        "pending_due_at": at(seconds=30), "total_alerts": 1}},
            {"at": at(seconds=5), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "suppressed", "event_kinds": [],
                        "suppressed": ["duplicate_failure"], "total_alerts": 1,
                        "pending_due_at": at(seconds=30)}},
            {"at": at(seconds=10), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "suppressed", "suppressed": ["duplicate_failure"],
                        "total_alerts": 1}},
        ],
    },
    {
        "name": "a_stale_signal_after_takeover_is_suppressed",
        "why": "After generation 2 takes over, a signal for generation 1 alerts nothing and "
               "changes nothing: it is suppressed as stale_generation.",
        "steps": [
            {"at": at(minutes=0), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "alerted_wait_backoff", "total_alerts": 1}},
            {"at": at(seconds=30), "tick": True,
             "expect": {"action": "take_over", "active_generation": 2, "writable": [2]}},
            {"at": at(seconds=40), "signal": sig(
                generation=1, pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "suppressed", "event_kinds": [],
                        "suppressed": ["stale_generation"], "writable": [2],
                        "total_alerts": 1, "total_takeovers": 1}},
        ],
    },
    {
        "name": "unconfirmed_exit_escalates_and_never_preempts",
        "why": "When no signal confirms the old process ended (no pid check, no exit status, no "
               "interrupted lane) the watchdog alerts and escalates exit_unconfirmed; it "
               "schedules no takeover and leaves the active generation as it was.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=None, exit_confirmed=None, exit_code=None,
                last_progress_at=at(minutes=10)),
             "expect": {"state": "no_progress", "reason": "silent_past_stall",
                        "action": "escalated", "event_kinds": ["alert", "escalation"],
                        "escalation_reasons": ["exit_unconfirmed"], "writable": [1],
                        "pending_due_at": None, "total_alerts": 1, "total_takeovers": 0}},
            {"at": at(minutes=70), "tick": True,
             "expect": {"action": "none", "total_takeovers": 0, "active_generation": 1}},
            {"at": at(minutes=71), "signal": sig(
                pid_alive=None, exit_confirmed=None, exit_code=None,
                last_progress_at=at(minutes=10)),
             "expect": {"action": "suppressed",
                        "suppressed": ["duplicate_failure", "duplicate_escalation"],
                        "total_alerts": 1, "escalation_reasons": ["exit_unconfirmed"]}},
        ],
    },
    {
        "name": "a_human_stop_is_never_taken_over",
        "why": "An explicit stop, or a lane standing stopped, alerts and escalates "
               "human_stopped even when the process is gone and the exit code is non-zero.",
        "steps": [
            {"at": at(minutes=60), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=1, explicit_stop=True),
             "expect": {"state": "explicit_error", "reason": "non_zero_exit",
                        "action": "escalated", "event_kinds": ["alert", "escalation"],
                        "escalation_reasons": ["human_stopped"], "writable": [],
                        "pending_due_at": None, "total_takeovers": 0}},
            {"at": at(minutes=61), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=0, lane_standing="stopped"),
             "expect": {"state": "process_dead", "reason": "ended_without_delivery",
                        "action": "suppressed",
                        "suppressed": ["duplicate_failure", "duplicate_escalation"],
                        "escalation_reasons": ["human_stopped"], "total_takeovers": 0}},
        ],
    },
    {
        "name": "exhausted_budget_escalates_urgently",
        "why": "With max_generations 2, generation 1 is taken over once; when generation 2 is "
               "also lost the budget is spent: escalate budget_exhausted urgently and never "
               "spawn generation 3.",
        "policy": {"max_generations": 2},
        "steps": [
            {"at": at(seconds=0), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "alerted_wait_backoff", "total_alerts": 1}},
            {"at": at(seconds=30), "tick": True,
             "expect": {"action": "take_over", "active_generation": 2, "writable": [2]}},
            {"at": at(seconds=40), "signal": sig(
                generation=2, pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "escalated", "event_kinds": ["alert", "escalation"],
                        "escalation_reasons": ["budget_exhausted"],
                        "urgent_escalations": 1, "writable": [], "pending_due_at": None,
                        "total_alerts": 2, "total_takeovers": 1}},
            {"at": at(minutes=5), "tick": True,
             "expect": {"action": "none", "total_takeovers": 1, "active_generation": 2}},
        ],
    },
    {
        "name": "running_cancels_a_pending_takeover",
        "why": "A generation that was reported lost and then reports fresh progress before the "
               "backoff ends cancels its pending takeover; no second writer appears.",
        "steps": [
            {"at": at(seconds=0), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "alerted_wait_backoff",
                        "pending_due_at": at(seconds=30), "total_alerts": 1}},
            {"at": at(seconds=10), "signal": sig(
                pid_alive=True, exit_confirmed=None, exit_code=None,
                last_progress_at=at(seconds=9)),
             "expect": {"state": "running", "reason": "progress_within_stall",
                        "action": "running", "event_kinds": [], "writable": [1],
                        "pending_due_at": None}},
            {"at": at(seconds=31), "tick": True,
             "expect": {"action": "none", "total_takeovers": 0, "active_generation": 1}},
        ],
    },
    {
        "name": "completion_closes_the_item_against_later_failures",
        "why": "Once delivery is proven and the item is closed, a later failure signal for the "
               "same or another generation is suppressed already_closed; nothing is taken over.",
        "steps": [
            {"at": at(minutes=0), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=0, checks_passed=True),
             "expect": {"state": "completed", "action": "completed",
                        "event_kinds": ["completed"], "writable": [],
                        "total_alerts": 0}},
            {"at": at(minutes=5), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "suppressed", "suppressed": ["already_closed"],
                        "event_kinds": [], "total_takeovers": 0}},
        ],
    },
    {
        "name": "a_second_completion_is_not_emitted_twice",
        "why": "Reporting the same completion twice writes one completed event; the duplicate "
               "is suppressed because the item is already closed.",
        "steps": [
            {"at": at(minutes=0), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=0, delivered=True),
             "expect": {"state": "completed", "action": "completed",
                        "event_kinds": ["completed"]}},
            {"at": at(minutes=1), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=0, delivered=True),
             "expect": {"action": "suppressed", "suppressed": ["already_closed"],
                        "event_kinds": []}},
        ],
    },
    {
        "name": "a_zero_tool_call_completion_is_still_completed",
        "why": "Delivery runs the other way from tool calls: a check that passed with zero "
               "tool calls is a completion.",
        "steps": [
            {"at": at(minutes=0), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=0, checks_passed=True,
                tool_calls=0),
             "expect": {"state": "completed", "reason": "delivery_proven",
                        "action": "completed", "total_alerts": 0}},
        ],
    },
    {
        "name": "a_malformed_signal_is_refused",
        "why": "A signal with generation 0, a pid-shaped work item or a non-boolean flag is "
               "refused and changes nothing.",
        "steps": [
            {"at": at(minutes=0), "signal": sig(generation=0),
             "expect": {"action": "refused", "refused": ["malformed_signal:generation_not_positive_integer"],
                        "event_kinds": [], "active_generation": 1}},
            {"at": at(minutes=1), "signal": sig(
                work_item="48213", pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "refused", "refused": ["malformed_signal:work_item_pid_like"]}},
            {"at": at(minutes=2), "signal": sig(
                pid_alive="yes",
                last_progress_at="yesterday"),
             "expect": {"action": "refused",
                        "refused": ["malformed_signal:pid_alive_not_boolean"]}},
        ],
    },
    {
        "name": "another_work_item_and_a_future_generation_are_refused",
        "why": "A watchdog is about one work item and one active generation: a signal for "
               "another item or a generation that does not exist yet is refused.",
        "steps": [
            {"at": at(minutes=0), "signal": sig(
                work_item="rec08#other", pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "refused", "refused": ["another_work_item"]}},
            {"at": at(minutes=1), "signal": sig(
                generation=2, pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "refused", "refused": ["future_generation"],
                        "active_generation": 1}},
        ],
    },
    {
        "name": "backoff_is_capped_at_backoff_max",
        "why": "The backoff cannot grow past backoff_max: with base 1h, factor 2 and max 2h, "
               "generations 2 and 3 both wait 2h at most.",
        "policy": {"backoff_base": "1h", "backoff_factor": 2, "backoff_max": "2h",
                   "max_generations": 4},
        "steps": [
            {"at": at(hours=0), "signal": sig(
                pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "alerted_wait_backoff",
                        "pending_due_at": at(hours=1), "total_alerts": 1}},
            {"at": at(hours=1), "tick": True,
             "expect": {"action": "take_over", "active_generation": 2}},
            {"at": at(hours=1, minutes=1), "signal": sig(
                generation=2, pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "alerted_wait_backoff",
                        "pending_due_at": at(hours=3, minutes=1), "total_alerts": 2}},
            {"at": at(hours=3), "tick": True,
             "expect": {"action": "wait_backoff", "total_takeovers": 1}},
            {"at": at(hours=3, minutes=1), "tick": True,
             "expect": {"action": "take_over", "active_generation": 3}},
            {"at": at(hours=3, minutes=2), "signal": sig(
                generation=3, pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "alerted_wait_backoff",
                        "pending_due_at": at(hours=5, minutes=2), "total_alerts": 3}},
            {"at": at(hours=5, minutes=2), "tick": True,
             "expect": {"action": "take_over", "active_generation": 4}},
            {"at": at(hours=5, minutes=3), "signal": sig(
                generation=4, pid_alive=False, exit_confirmed=True, exit_code=1),
             "expect": {"action": "escalated", "escalation_reasons": ["budget_exhausted"],
                        "total_takeovers": 3}},
        ],
    },
]

SCENARIO_NAMES = [scenario["name"] for scenario in SCENARIOS]
