#!/usr/bin/env python3
"""REC-07 (#427): the counterexamples, as data.

Every scenario is a canonical event stream, the moments it is judged at, and what a reader of
the protocol expects there. `replay.py` runs them all and writes `results/scenarios.json`; the
tests run them again and hold each expectation. All of it is synthetic: no real executor, no
real work item, a fixed clock that starts at 2026-12-01T00:00:00Z.

The expectations are written from the protocol, not from the code: a scenario that fails is a
finding about the judge or about the protocol, and either is fixed in its own place.
"""
from __future__ import annotations

from datetime import timedelta

import claim_lease as cl

T0 = cl.parse_time("2026-12-01T00:00:00Z")
WORK_ITEM = "rec07#demo"


def at(hours: float) -> str:
    return cl.fmt_time(T0 + timedelta(hours=hours))


def ev(kind: str, seq: int, hours: float, work_item: str = WORK_ITEM, **fields) -> dict:
    work_item = fields.pop("work_item", work_item)
    record = {"schema": cl.SCHEMA, "kind": kind, "work_item": work_item, "seq": seq,
              "at": at(hours), "source": "issue_comment"}
    record.update(fields)
    return record


def claim(seq, hours, executor, run, generation, timeout_hours, **fields):
    return ev("claim", seq, hours, executor=executor, run=run, generation=generation,
              timeout=at(timeout_hours) if timeout_hours is not None else None, **fields)


def renew(seq, hours, executor, run, generation, timeout_hours, **fields):
    return ev("renew", seq, hours, executor=executor, run=run, generation=generation,
              timeout=at(timeout_hours), **fields)


def release(seq, hours, executor, run, generation, **fields):
    return ev("release", seq, hours, executor=executor, run=run, generation=generation, **fields)


def handoff(seq, hours, executor, run, generation, to_executor, to_run, new_generation,
            timeout_hours, **fields):
    return ev("handoff", seq, hours, executor=executor, run=run, generation=generation,
              to_executor=to_executor, to_run=to_run, new_generation=new_generation,
              timeout=at(timeout_hours), **fields)


def note(seq, hours, executor="exec-b", run="run-b1", text="is anyone on this?", **fields):
    return ev("note", seq, hours, executor=executor, run=run, text=text, **fields)


def pr(seq, hours, number, action, executor="", run="", **fields):
    return ev("pr", seq, hours, pr=number, action=action, executor=executor, run=run, **fields)


def check(seq, hours, executor, run, result, authority="host", **fields):
    return ev("check", seq, hours, executor=executor, run=run, result=result,
              authority=authority, **fields)


A, A1, A2 = "exec-a", "run-a1", "run-a2"
B, B1 = "exec-b", "run-b1"
C, C1 = "exec-c", "run-c1"

SCENARIOS: list[dict] = [
    {
        "name": "open_item_is_unowned",
        "why": "A comment on an item nobody claimed leaves it unowned: there is nothing to inherit.",
        "events": [note(1, 0, text="anyone?")],
        "checks": [{"now": at(1), "expect": {
            "state": "open", "holder": None, "generation": 0, "trace": ["noted"],
            "may_write": [], "last_end": None,
            "resume": [(A, A1, 1, "write_refused", "never_held")],
            "identify": [(A, A1, "unowned")]}}],
    },
    {
        "name": "a_valid_claim_holds",
        "why": "A structured claim with every field is valid until its own timeout.",
        "events": [claim(1, 0, A, A1, 1, 8)],
        "checks": [{"now": at(1), "expect": {
            "state": "valid", "holder": {"executor": A, "run": A1, "generation": 1,
                                         "deadline": at(8), "ends_at": at(32), "renewals": 0},
            "generation": 1, "next_change_at": at(8), "trace": ["accepted"],
            "may_write": [(A, A1, 1)],
            "resume": [(A, A1, 1, "write_allowed", None), (B, B1, 1, "write_refused", "held_by_other"),
                       (A, A1, 2, "write_refused", "generation_mismatch")],
            "identify": [(A, A1, "self_current"), (B, B1, "other")]}}],
    },
    {
        "name": "first_valid_claim_wins_a_race",
        "why": "Two claims in the same second: the host's order decides, the first valid one holds.",
        "events": [claim(1, 0, A, A1, 1, 8), claim(2, 0, B, B1, 1, 8)],
        "checks": [{"now": at(1), "expect": {
            "state": "valid", "holder": {"executor": A, "run": A1, "generation": 1},
            "trace": ["accepted", "lost_race"],
            "reasons": {2: ["held_by_valid_lease", "stale_generation"]},
            "resume": [(B, B1, 1, "write_refused", "held_by_other")]}}],
    },
    {
        "name": "a_competing_claim_does_not_disturb_a_valid_lease",
        "why": "Neither a rival claim nor a comment cuts a valid lease short, and a comment made "
               "while the lease was valid does not pre-start the check once it is past due.",
        "events": [claim(1, 0, A, A1, 1, 8), claim(2, 2, B, B1, 2, 20), note(3, 3, C, C1)],
        "checks": [
            {"now": at(4), "expect": {"state": "valid", "holder": {"executor": A, "run": A1},
                                      "trace": ["accepted", "lost_race", "noted"],
                                      "no_probe": True}},
            {"now": at(9), "expect": {"state": "missing", "next_change_at": at(32),
                                      "no_probe": True}},
            {"now": at(33), "expect": {"state": "expired", "holder": None}}],
    },
    {
        "name": "silence_is_not_absence",
        "why": "A long task that says nothing is still the holder: no comment is not a reason to take it.",
        "events": [claim(1, 0, A, A1, 1, 12), claim(2, 6, B, B1, 2, 20)],
        "checks": [{"now": at(11.9), "expect": {
            "state": "valid", "holder": {"executor": A, "run": A1},
            "trace": ["accepted", "lost_race"]}}],
    },
    {
        "name": "renew_extends_the_lease",
        "why": "A long task renews with its generation; the deadline moves, the generation does not.",
        "events": [claim(1, 0, A, A1, 1, 8), renew(2, 6, A, A1, 1, 20)],
        "checks": [
            {"now": at(9), "expect": {"state": "valid",
                                      "holder": {"executor": A, "run": A1, "generation": 1,
                                                 "deadline": at(20), "renewals": 1},
                                      "next_change_at": at(20), "trace": ["accepted", "renewed"]}},
            {"now": at(21), "expect": {"state": "missing", "next_change_at": at(44)}}],
    },
    {
        "name": "past_due_is_missing_then_expired",
        "why": "Past its timeout the holder is missing, not gone: it may still renew, and nobody "
               "may claim until the bounded check has run out.",
        "events": [claim(1, 0, A, A1, 1, 4)],
        "checks": [
            {"now": at(5), "expect": {"state": "missing", "next_change_at": at(28), "may_write": [],
                                      "resume": [(A, A1, 1, "write_refused", "lease_past_due")]}},
            {"now": at(29), "expect": {"state": "expired", "last_end": "expired", "generation": 1,
                                       "resume": [(A, A1, 1, "write_refused", "lease_ended")]}}],
    },
    {
        "name": "a_plain_comment_starts_a_bounded_check",
        "why": "An ordinary comment on a past-due claim opens the check window and nothing else; "
               "when it runs out the item is claimable.",
        "events": [claim(1, 0, A, A1, 1, 4), note(2, 5), claim(3, 8, B, B1, 2, 20)],
        "checks": [
            {"now": at(6), "expect": {"state": "missing", "next_change_at": at(7),
                                      "holder": {"executor": A, "run": A1},
                                      "detail": {2: {"triggered_probe": True}}}},
            {"now": at(7.5), "expect": {"state": "expired"}},
            {"now": at(9), "expect": {"state": "valid", "holder": {"executor": B, "run": B1,
                                                                   "generation": 2},
                                      "trace": ["accepted", "noted", "accepted"],
                                      "resume": [(A, A1, 1, "write_refused", "superseded")]}}],
    },
    {
        "name": "the_holder_answers_the_check",
        "why": "A renewal inside the check window keeps the claim; the check is over.",
        "events": [claim(1, 0, A, A1, 1, 4), note(2, 5), renew(3, 6, A, A1, 1, 12)],
        "checks": [{"now": at(7), "expect": {
            "state": "valid", "holder": {"executor": A, "run": A1, "deadline": at(12)},
            "trace": ["accepted", "noted", "renewed"], "no_probe": True}}],
    },
    {
        "name": "a_comment_never_grants_ownership",
        "why": "Neither the asker's comment nor the holder's own comment is a claim or a renewal.",
        "events": [note(1, 0, B, B1, "I'll take this one"), claim(2, 1, A, A1, 1, 4),
                   note(3, 5, A, A1, "still working on it")],
        "checks": [
            {"now": at(0.5), "upto_seq": 1, "expect": {
                "state": "open", "may_write": [], "holder": None,
                "resume": [(B, B1, 1, "write_refused", "never_held")]}},
            {"now": at(6), "expect": {"state": "missing", "next_change_at": at(7),
                                      "holder": {"executor": A, "run": A1, "deadline": at(4),
                                                 "renewals": 0}}},
            {"now": at(8), "expect": {"state": "expired"}}],
    },
    {
        "name": "delayed_recovery_inside_the_window",
        "why": "A holder that comes back after a long silence, with nobody waiting, may renew.",
        "events": [claim(1, 0, A, A1, 1, 4), renew(2, 20, A, A1, 1, 30)],
        "checks": [{"now": at(21), "expect": {
            "state": "valid", "holder": {"executor": A, "run": A1, "deadline": at(30)},
            "trace": ["accepted", "renewed"]}}],
    },
    {
        "name": "delayed_recovery_after_the_window",
        "why": "Past the window the claim has lapsed: the late renewal is refused and the holder "
               "has to claim again, with a new generation.",
        "events": [claim(1, 0, A, A1, 1, 4), renew(2, 29, A, A1, 1, 40),
                   claim(3, 29.5, A, A1, 2, 40)],
        "checks": [{"now": at(30), "expect": {
            "state": "valid", "holder": {"executor": A, "run": A1, "generation": 2},
            "trace": ["accepted", "refused", "accepted"], "reasons": {2: ["lease_expired"]}}}],
    },
    {
        "name": "an_old_instance_that_wakes_up_is_refused",
        "why": "After the item moved on, every act of the old instance with its old generation is "
               "refused, and it may not write.",
        "events": [claim(1, 0, A, A1, 1, 4), claim(2, 29, B, B1, 2, 40),
                   renew(3, 30, A, A1, 1, 60), release(4, 30, A, A1, 1),
                   handoff(5, 30, A, A1, 1, C, C1, 3, 60), claim(6, 30, A, A1, 1, 60)],
        "checks": [{"now": at(31), "expect": {
            "state": "valid", "holder": {"executor": B, "run": B1, "generation": 2},
            "trace": ["accepted", "accepted", "refused", "refused", "refused", "lost_race"],
            "reasons": {3: ["generation_mismatch"], 4: ["generation_mismatch"],
                        5: ["generation_mismatch"],
                        6: ["held_by_valid_lease", "stale_generation"]},
            "resume": [(A, A1, 1, "write_refused", "superseded")],
            "identify": [(A, A1, "other")]}}],
    },
    {
        "name": "a_new_instance_does_not_inherit",
        "why": "The same executor's new run is not the holder: it cannot renew, it cannot claim, "
               "and it writes only after an explicit handoff that names the old generation.",
        "events": [claim(1, 0, A, A1, 1, 8), renew(2, 2, A, A2, 1, 20),
                   claim(3, 2, A, A2, 2, 20), handoff(4, 3, A, A2, 1, A, A2, 2, 12)],
        "checks": [
            {"now": at(2.5), "upto_seq": 3, "expect": {
                "state": "valid", "holder": {"executor": A, "run": A1, "generation": 1},
                "trace": ["accepted", "refused", "held_by_own_other_run"],
                "reasons": {2: ["run_mismatch"], 3: ["new_instance_cannot_inherit"]},
                "resume": [(A, A2, 1, "write_refused", "new_instance_cannot_inherit")],
                "identify": [(A, A2, "self_new_instance"), (A, A1, "self_current")]}},
            {"now": at(4), "expect": {
                "state": "valid", "holder": {"executor": A, "run": A2, "generation": 2},
                "trace": ["accepted", "refused", "held_by_own_other_run", "handed_off"],
                "detail": {4: {"self_handoff": True}},
                "resume": [(A, A2, 2, "write_allowed", None),
                           (A, A1, 1, "write_refused", "superseded_by_own_newer_run")],
                "identify": [(A, A1, "self_old_instance"), (A, A2, "self_current")]}}],
    },
    {
        "name": "an_anonymous_claim_does_not_block_forever",
        "why": "A claim with no executor holds nothing for long, grants no write, and gives way "
               "to a structured claim after a bounded check.",
        "events": [claim(1, 0, "", "", None, None), claim(2, 2, B, B1, 1, 20)],
        "checks": [
            {"now": at(1), "upto_seq": 1, "expect": {
                "state": "incomplete", "may_write": [], "generation": 0,
                "holder": {"executor": "", "run": "", "generation": None, "complete": False},
                "holder_problems": ["missing_executor", "missing_generation", "missing_run",
                                    "missing_timeout"],
                "next_change_at": at(8),
                "resume": [("", "", None, "write_refused", "evidence_incomplete")],
                "identify": [(A, A1, "anonymous")]}},
            {"now": at(3), "expect": {"state": "incomplete", "next_change_at": at(4),
                                      "trace": ["incomplete", "pending_probe"]}},
            {"now": at(5), "expect": {"state": "valid", "holder": {"executor": B, "run": B1},
                                      "trace": ["incomplete", "pending_probe", "accepted"]}}],
    },
    {
        "name": "an_anonymous_claim_lapses",
        "why": "Nobody asks, and after the incomplete hold's own limit the item is claimable.",
        "events": [claim(1, 0, "anonymous", "", None, None)],
        "checks": [
            {"now": at(7), "expect": {"state": "incomplete",
                                      "holder_problems": ["anonymous_executor", "missing_generation",
                                                          "missing_run", "missing_timeout"]}},
            {"now": at(9), "expect": {"state": "expired", "holder": None}}],
    },
    {
        "name": "a_claim_without_a_generation_is_incomplete",
        "why": "No generation, no fence: the claim cannot be validated for a write.",
        "events": [claim(1, 0, A, A1, None, 8)],
        "checks": [{"now": at(1), "expect": {
            "state": "incomplete", "holder_problems": ["missing_generation"], "may_write": [],
            "resume": [(A, A1, None, "write_refused", "evidence_incomplete")]}}],
    },
    {
        "name": "a_claim_without_a_timeout_is_incomplete",
        "why": "No timeout, no end: a claim that never ends is not a claim.",
        "events": [claim(1, 0, A, A1, 1, None)],
        "checks": [{"now": at(7), "expect": {
            "state": "incomplete", "holder_problems": ["missing_timeout"],
            "next_change_at": at(8)}}],
    },
    {
        "name": "a_claim_whose_timeout_has_passed_is_incomplete",
        "why": "A claim that is already past its own deadline when it is read is not evidence of work.",
        "events": [claim(1, 0, A, A1, 1, -1)],
        "checks": [{"now": at(1), "expect": {
            "state": "incomplete", "holder_problems": ["timeout_not_after_event"]}}],
    },
    {
        "name": "an_unknown_schema_version_is_incomplete",
        "why": "A version this judge does not speak is evidence it cannot read, and it lapses.",
        "events": [dict(claim(1, 0, A, A1, 1, 8), schema="harness.claim-lease/v2")],
        "checks": [
            {"now": at(1), "expect": {"state": "incomplete",
                                      "holder_problems": ["unsupported_schema"]}},
            {"now": at(9), "expect": {"state": "expired"}}],
    },
    {
        "name": "a_process_id_a_path_and_an_account_are_not_identities",
        "why": "The protocol refuses to identify anybody by a pid, a machine path or an account.",
        "events": [claim(1, 0, "48213", "/home/agent/run", 1, 8),
                   claim(2, 0.1, "bot@example.com", "run-b1", 1, 8, work_item="rec07#other")],
        "checks": [{"now": at(1), "expect": {
            "state": "incomplete",
            "holder_problems": ["executor_is_pid_like", "run_is_path_like"]}}],
        "other": {"rec07#other": {"state": "incomplete",
                                  "holder_problems": ["executor_is_account_like"]}},
    },
    {
        "name": "a_mirror_event_is_not_on_the_stream",
        "why": "A claim that only a local mirror has seen has no place in the canonical order and "
               "changes nothing.",
        "events": [note(1, 0), {k: v for k, v in claim(2, 0.5, A, A1, 1, 8).items() if k != "seq"}],
        "checks": [{"now": at(1), "expect": {"state": "open", "holder": None, "trace": ["noted"]}}],
        "ignored": [["no_canonical_position"]],
    },
    {
        "name": "an_unknown_kind_is_ignored",
        "why": "A kind this version does not know is not read as a claim.",
        "events": [note(1, 0), ev("ack", 2, 0.5, executor=A, run=A1)],
        "checks": [{"now": at(1), "expect": {
            "state": "open", "trace": ["noted", "ignored"], "reasons": {2: ["unknown_kind"]}}}],
    },
    {
        "name": "an_open_pull_request_must_be_continued",
        "why": "When the claim over an open pull request has lapsed, the next claim has to name "
               "that pull request; the producer that comes back may not write.",
        "events": [claim(1, 0, A, A1, 1, 4), pr(2, 1, 55, "opened", A, A1),
                   claim(3, 30, B, B1, 2, 40), claim(4, 31, C, C1, 3, 40, pr=55)],
        "checks": [
            {"now": at(29.5), "expect": {"state": "hijack_pr", "open_prs": [55], "covered_prs": []}},
            {"now": at(30.5), "expect": {
                "state": "hijack_pr", "trace": ["accepted", "pr_opened", "refused"],
                "reasons": {3: ["open_pr_not_acknowledged"]}}},
            {"now": at(32), "expect": {
                "state": "valid", "holder": {"executor": C, "run": C1, "generation": 3},
                "covered_prs": [],
                "resume": [(A, A1, 1, "write_refused", "superseded")]}}],
    },
    {
        "name": "a_merged_pull_request_must_be_acknowledged",
        "why": "A restart after a merged pull request has to say which one it follows; a merge "
               "does not close the item, and it does not license a blind restart either.",
        "events": [claim(1, 0, A, A1, 1, 4), pr(2, 1, 55, "opened", A, A1),
                   pr(3, 2, 55, "merged", A, A1), claim(4, 30, B, B1, 2, 40),
                   claim(5, 31, B, B1, 2, 40, pr=55)],
        "checks": [
            {"now": at(29.5), "expect": {"state": "expired", "merged_prs": [55]}},
            {"now": at(30.5), "expect": {"state": "expired",
                                         "reasons": {4: ["merged_pr_not_acknowledged"]}}},
            {"now": at(32), "expect": {"state": "valid", "holder": {"executor": B, "run": B1}}},
        ],
    },
    {
        "name": "one_executor_follows_its_own_pull_request",
        "why": "The executor that produced a pull request needs no acknowledgement to follow it; "
               "naming a pull request of another item is refused.",
        "events": [claim(1, 0, A, A1, 1, 4), pr(2, 1, 55, "opened", A, A1),
                   pr(3, 2, 55, "merged", A, A1), claim(4, 28.5, B, B1, 2, 40, pr=99),
                   claim(5, 29, A, A2, 2, 40)],
        "checks": [{"now": at(30), "expect": {
            "state": "valid", "holder": {"executor": A, "run": A2, "generation": 2},
            "trace": ["accepted", "pr_opened", "pr_merged", "refused", "accepted"],
            "reasons": {4: ["unknown_pr"]}}}],
    },
    {
        "name": "a_pull_request_by_somebody_else_does_not_move_a_valid_lease",
        "why": "A pull request opened while a valid claim holds is reported, not adopted; it is "
               "what the next holder has to continue once the claim has lapsed.",
        "events": [claim(1, 0, A, A1, 1, 4), pr(2, 1, 77, "opened", B, B1)],
        "checks": [
            {"now": at(2), "expect": {"state": "valid", "holder": {"executor": A, "run": A1},
                                      "open_prs": [77], "covered_prs": []}},
            {"now": at(29), "expect": {"state": "hijack_pr", "open_prs": [77]}}],
    },
    {
        "name": "a_closed_pull_request_needs_no_acknowledgement",
        "why": "A pull request that was closed unmerged is abandoned work, not something to continue.",
        "events": [claim(1, 0, A, A1, 1, 4), pr(2, 1, 55, "opened", A, A1),
                   pr(3, 2, 55, "closed", A, A1), claim(4, 30, B, B1, 2, 40)],
        "checks": [{"now": at(31), "expect": {
            "state": "valid", "holder": {"executor": B, "run": B1}, "trace": [
                "accepted", "pr_opened", "pr_closed", "accepted"]}}],
    },
    {
        "name": "the_hosts_check_ends_a_hold",
        "why": "The host's own record that the run is gone ends the hold at once.",
        "events": [claim(1, 0, A, A1, 1, 8), check(2, 2, A, A1, "gone"),
                   claim(3, 3, B, B1, 2, 20)],
        "checks": [
            {"now": at(2.5), "expect": {"state": "expired", "last_end": "checked_gone",
                                        "trace": ["accepted", "holder_confirmed_gone"]}},
            {"now": at(4), "expect": {"state": "valid", "holder": {"executor": B, "run": B1}}},
        ],
    },
    {
        "name": "a_check_in_a_comment_decides_nothing",
        "why": "The same sentence in a comment is a comment: it opens the bounded check.",
        "events": [claim(1, 0, A, A1, 1, 8), check(2, 2, A, A1, "gone", authority="comment")],
        "checks": [
            {"now": at(3), "expect": {"state": "valid", "trace": ["accepted", "untrusted"],
                                      "reasons": {2: ["check_without_host_authority"]}}},
            {"now": at(9), "expect": {"state": "missing", "next_change_at": at(32),
                                      "no_probe": True}},
            {"now": at(33), "expect": {"state": "expired"}}],
    },
    {
        "name": "a_check_that_the_holder_is_alive_closes_the_probe",
        "why": "The host's record that the run is alive answers the check; the holder keeps its "
               "claim until the ceiling, not beyond it.",
        "events": [claim(1, 0, A, A1, 1, 4), note(2, 5), check(3, 6, A, A1, "alive")],
        "checks": [
            {"now": at(7), "expect": {"state": "missing", "next_change_at": at(28), "no_probe": True,
                                      "trace": ["accepted", "noted", "holder_confirmed_alive"]}},
            {"now": at(29), "expect": {"state": "expired"}}],
    },
    {
        "name": "a_check_aimed_at_another_run_changes_nothing",
        "why": "A check about a run that is not the holder is not evidence about the holder.",
        "events": [claim(1, 0, A, A1, 1, 8), check(2, 2, A, A2, "gone"),
                   check(3, 2.1, B, B1, "gone")],
        "checks": [{"now": at(3), "expect": {
            "state": "valid", "trace": ["accepted", "not_applicable", "not_applicable"]}}],
    },
    {
        "name": "handoff_moves_the_claim",
        "why": "A handoff names the generation it takes from and mints the next one; after it the "
               "old holder may not write and the new one may.",
        "events": [claim(1, 0, A, A1, 1, 8), handoff(2, 2, A, A1, 1, B, B1, 2, 12),
                   handoff(3, 4, A, A1, 1, C, C1, 3, 20),
                   handoff(4, 4.1, B, B1, 2, C, C1, 2, 20), release(5, 4.2, A, A1, 1)],
        "checks": [{"now": at(5), "expect": {
            "state": "valid", "holder": {"executor": B, "run": B1, "generation": 2},
            "trace": ["accepted", "handed_off", "refused", "refused", "refused"],
            "reasons": {3: ["generation_mismatch"], 4: ["bad_new_generation"],
                        5: ["generation_mismatch"]},
            "resume": [(B, B1, 2, "write_allowed", None),
                       (A, A1, 1, "write_refused", "superseded")]}}],
    },
    {
        "name": "a_handoff_needs_a_target_and_a_new_generation",
        "why": "A handoff to nobody, or one that does not raise the generation, is refused.",
        "events": [claim(1, 0, A, A1, 1, 8), handoff(2, 2, A, A1, 1, "", "", 2, 12),
                   handoff(3, 2.1, A, A1, 1, B, B1, 1, 12)],
        "checks": [{"now": at(3), "expect": {
            "state": "valid", "holder": {"executor": A, "run": A1, "generation": 1},
            "trace": ["accepted", "refused", "refused"],
            "reasons": {2: ["missing_handoff_target"], 3: ["bad_new_generation"]}}}],
    },
    {
        "name": "a_handoff_after_the_claim_lapsed_is_refused",
        "why": "There is nothing left to hand off once the claim has lapsed.",
        "events": [claim(1, 0, A, A1, 1, 4), handoff(2, 29, A, A1, 1, B, B1, 2, 40)],
        "checks": [{"now": at(30), "expect": {
            "state": "expired", "trace": ["accepted", "refused"],
            "reasons": {2: ["lease_expired"]}}}],
    },
    {
        "name": "release_gives_the_item_back",
        "why": "The holder gives the item back with its generation; a stale release does not free "
               "somebody else's claim.",
        "events": [claim(1, 0, A, A1, 1, 8), release(2, 2, A, A1, 1), claim(3, 3, B, B1, 2, 20),
                   release(4, 4, A, A1, 1)],
        "checks": [
            {"now": at(2.5), "expect": {"state": "open", "last_end": "released", "generation": 1}},
            {"now": at(5), "expect": {"state": "valid", "holder": {"executor": B, "run": B1},
                                      "trace": ["accepted", "released", "accepted", "refused"],
                                      "reasons": {4: ["generation_mismatch"]}}}],
    },
    {
        "name": "a_release_while_past_due_still_counts",
        "why": "A holder that is past due but not yet replaced may still give the item back.",
        "events": [claim(1, 0, A, A1, 1, 4), release(2, 5, A, A1, 1)],
        "checks": [{"now": at(6), "expect": {"state": "open", "trace": ["accepted", "released"]}}],
    },
    {
        "name": "only_the_holder_renews",
        "why": "Somebody else with the right generation, or the holder with the wrong one, is refused.",
        "events": [claim(1, 0, A, A1, 1, 8), renew(2, 2, B, B1, 1, 20),
                   renew(3, 2.1, A, A1, 2, 20)],
        "checks": [{"now": at(3), "expect": {
            "state": "valid", "holder": {"executor": A, "run": A1, "deadline": at(8)},
            "trace": ["accepted", "refused", "refused"],
            "reasons": {2: ["not_holder"], 3: ["generation_mismatch"]}}}],
    },
    {
        "name": "a_renewal_without_a_timeout_is_refused",
        "why": "A renewal that does not say how long for is not a renewal.",
        "events": [claim(1, 0, A, A1, 1, 8),
                   ev("renew", 2, 2, executor=A, run=A1, generation=1)],
        "checks": [{"now": at(3), "expect": {
            "state": "valid", "holder": {"deadline": at(8), "renewals": 0},
            "trace": ["accepted", "refused"], "reasons": {2: ["incomplete_event"]}}}],
    },
    {
        "name": "a_timeout_is_capped",
        "why": "A claim may not hold an item for a month by saying so; a long task renews.",
        "events": [claim(1, 0, A, A1, 1, 720)],
        "checks": [
            {"now": at(1), "expect": {"state": "valid", "holder": {"deadline": at(168)},
                                      "detail": {1: {"timeout_capped": True}}}},
            {"now": at(169), "expect": {"state": "missing"}}],
    },
    {
        "name": "a_claim_below_the_counter_is_stale",
        "why": "Generations only go up: a replayed or guessed claim with an old generation is refused.",
        "events": [claim(1, 0, A, A1, 5, 8), release(2, 2, A, A1, 5), claim(3, 3, B, B1, 4, 20)],
        "checks": [{"now": at(4), "expect": {
            "state": "open", "generation": 5, "trace": ["accepted", "released", "refused"],
            "reasons": {3: ["stale_generation"]}}}],
    },
    {
        "name": "waiting_claims_are_settled_in_server_order",
        "why": "Claims that wait for a past-due hold to end are settled at that moment, the first "
               "acceptable one in server order first.",
        "events": [claim(1, 0, A, A1, 1, 4), claim(2, 5, B, B1, 2, 20),
                   claim(3, 6, C, C1, 3, 20)],
        "checks": [{"now": at(8), "expect": {
            "state": "valid", "holder": {"executor": B, "run": B1, "generation": 2},
            "trace": ["accepted", "pending_probe", "pending_probe", "accepted", "lost_race"],
            "resolved": {2: at(7), 3: at(7)}, "reasons": {3: ["held_by_earlier_claim"]}}}],
    },
    {
        "name": "a_stale_waiting_claim_is_skipped",
        "why": "A waiting claim with a generation that is not above the counter loses its turn.",
        "events": [claim(1, 0, A, A1, 1, 4), claim(2, 5, B, B1, 1, 20)],
        "checks": [{"now": at(8), "expect": {
            "state": "expired", "trace": ["accepted", "pending_probe", "refused"],
            "reasons": {2: ["stale_generation"]}, "resolved": {2: at(7)}}}],
    },
    {
        "name": "the_future_is_not_visible",
        "why": "A record the server has not reached yet is not read.",
        "events": [claim(1, 0, A, A1, 1, 8), claim(2, 5, B, B1, 2, 20)],
        "checks": [{"now": at(1), "expect": {
            "state": "valid", "holder": {"executor": A, "run": A1},
            "trace": ["accepted"], "future_events": 1}}],
    },
    {
        "name": "copies_of_an_event_are_one_event",
        "why": "The same event seen through four carriers is one event, whatever order it arrives in.",
        "events": [claim(1, 0, A, A1, 1, 8, event_id="e1"), renew(2, 6, A, A1, 1, 20, event_id="e2")],
        "checks": [{"now": at(7), "expect": {
            "state": "valid", "holder": {"deadline": at(20)},
            "trace": ["accepted", "renewed"], "same_through_carriers": True}}],
    },
    {
        "name": "copies_that_disagree_are_reported",
        "why": "Two records with one event id and different content: the earliest in server order "
               "is used, and the disagreement is reported.",
        "events": [claim(1, 0, A, A1, 1, 8, event_id="e1"),
                   claim(2, 1, B, B1, 2, 20, event_id="e1")],
        "checks": [{"now": at(2), "expect": {
            "state": "valid", "holder": {"executor": A, "run": A1},
            "trace": ["accepted"], "disagreements": 1}}],
    },
]


def by_name(name: str) -> dict:
    for scenario in SCENARIOS:
        if scenario["name"] == name:
            return scenario
    raise KeyError(name)
