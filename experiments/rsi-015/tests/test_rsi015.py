#!/usr/bin/env python3
"""RSI-015 (#90) tests: the switchable timing policy before RSI-005 reserves or builds a candidate.

Covers:
  * real queue/timing output + explicit candidate mapping; missing mapping or key evidence is
    refused, never defaulted to allow;
  * first candidate deferred -> next eligible candidate selected, exploration slot preserved;
  * all deferred -> scheduling ends normally with next review time, trigger signal and owner;
    nothing reserved, no worker, no experiment slot consumed; the four outcomes distinguished
    (deferred-this-round vs no candidate vs budget insufficient vs human pause);
  * the #88 deferral clock triggers (recheck due, trigger met, latest start, wait cap, expiry
    fallback), duplicate triggers, persisted state and crash recovery without double reserve;
  * authorization granted/required/unknown; budget caps required (no absolute caps -> offline
    only, never a paid dispatch); parent round `next_hypothesis` mismatch reported;
  * pilot: only the registered small experiment runs, stops at its cap or when the answer is
    obtained; review/failure/retry settled truthfully;
  * switching the policy OFF reproduces the original #22 path (byte-identical state shape);
  * the three-scheduling demo on isolated data (A deferred -> B starts; no new evidence -> B not
    redone and A not reserved; A gets evidence and passes re-review -> A starts exactly once).

Run: python3 experiments/rsi-015/tests/test_rsi015.py
Prints `ok - <name>` lines and a final `rsi015 tests: N/N passed` summary.
Standard library Python only; no model calls, no network, never the real home.
"""
from __future__ import annotations

import copy
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
REPO = ROOT.parent.parent
LOOP = REPO / "experiments" / "rsi-005" / "loop.py"
STUB = REPO / "experiments" / "rsi-005" / "tests" / "stub_harness.py"
BINARY = os.environ.get("HARNESS_BIN") or str(REPO / "target" / "debug" / "harness")
sys.path.insert(0, str(ROOT))
sys.path.append(str(ROOT.parent))

import policy  # noqa: E402
from side_by_side import side_by_side  # noqa: E402

NOW = "2026-12-22T10:00:00Z"

# Ends what hangs, and says nothing else: how long a round takes is the machine's business.
HANG_SECONDS = 1800


def load(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def reconcile_doc(committed_tokens=0, committed_cost=0, token_cap=30000, cost_cap=300000, capped=True):
    doc = {
        "round": "econ-r1",
        "capped": capped,
        "token_cap": None if not capped else token_cap * 2,
        "cost_ceiling_micro": None if not capped else cost_cap * 2,
        "committed_tokens": committed_tokens,
        "committed_cost_micro": committed_cost,
        "sessions": [
            {"session": "rsi", "token_cap": token_cap if capped else None,
             "cost_ceiling_micro": cost_cap if capped else None,
             "committed_tokens": committed_tokens, "committed_cost_micro": committed_cost},
            {"session": "org", "token_cap": None, "cost_ceiling_micro": None,
             "committed_tokens": 0, "committed_cost_micro": 0},
        ],
    }
    return doc


def queue_doc(cases):
    """A real-shaped `evolve queue --timing FILE --json` output for `cases`.

    `cases` is a list of (queue_id, decision, slot, extra). The queue ranked/exploration lists
    and timing.decisions carry the same ids, as the binary prints them.
    """
    ranked, exploration, reopened, decisions = [], [], [], []
    for qid, decision, slot, extra in cases:
        entry = {
            "id": qid,
            "kind": "candidate",
            "plan": {
                "impact": 2.0, "repeat": 1.0, "hypothesis": "hypothesis for %s" % qid,
                "source": ["stall:claims:x"], "source_kind": "stall", "task": "T-1",
            },
            "observations": 2, "score": 1.0, "effective_score": 1.0, "manual": False,
            "reasons": ["synthetic"], "reopened": None,
        }
        {"ranked": ranked, "exploration": exploration, "reopened": reopened}[slot].append(entry)
        row = {
            "id": qid, "version": "v1", "hypothesis": entry["plan"]["hypothesis"],
            "evidence": ["journal:stall:claims:x"], "reconsider_if": "the wall stops",
            "authorization": extra.get("authorization", "granted"),
            "signal": extra.get("signal", "none"),
            "latest_start": extra.get("latest_start"),
            "costs": extra.get("costs", {}), "pilot": extra.get("pilot"),
            "wait": extra.get("wait"),
            "decision": decision, "reason": extra.get("reason", "synthetic reason"),
            "next": extra.get("next", "synthetic next"),
        }
        decisions.append(row)
    return {
        "slots": 10, "explore_percent": 20, "ranked": ranked, "exploration": exploration,
        "suppressed": [], "reopened": reopened, "manual": [],
        "timing": {"as_of": NOW, "decisions": decisions},
    }


def candidate_entry(candidate_id, queue_id, *, auth="granted", patch="experiments/rsi-005/patches/brief-budget.patch",
                    reserve_tokens=15000, deferral=None, pilot=None, hypothesis="h", proposal_usage=None,
                    pilot_stop_after_step=None):
    plan = {
        "patch": patch, "hypothesis": hypothesis, "reserve_tokens": reserve_tokens,
        "allowed_paths": ["rust/src/brief.rs", "rust/src/config.rs", "docs/configuration.md"],
        "prep": "auto",
        "proposal_usage": proposal_usage or {"input": 12000, "output": 2000, "cache_read": 0, "cache_write": 0},
    }
    if deferral is not None:
        plan["deferral"] = deferral
    if pilot_stop_after_step:
        plan["pilot_stop_after_step"] = pilot_stop_after_step
    entry = {
        "candidate_id": candidate_id, "queue_id": queue_id,
        "authorization": {"status": auth}, "plan": plan,
    }
    if pilot is not None:
        entry["pilot"] = pilot
    return entry


def mapping_doc(*entries):
    return {"schema": policy.POLICY_SCHEMA, "description": "test mapping", "candidates": list(entries)}


def wait_case(review_at="2026-12-23T09:00:00Z", owner="rsi-owner", trigger="upstream note",
              fallback="start now", **over):
    case = {
        "authorization": "granted", "signal": "none",
        "wait": {"owner": owner, "trigger": trigger, "review_at": review_at, "fallback": fallback},
        "costs": {"human_minutes": {"save": 60, "delay": 5, "review": 5, "basis": "test"}},
    }
    case.update(over)
    return case


def default_deferral(**over):
    d = {
        "owner": "rsi-owner",
        "wait_cap_at": "2026-12-25T00:00:00Z",
        "max_reviews": 3, "max_cost_micro": 10000, "per_review_micro": 500, "wait_per_hour_micro": 0,
        "fallback": "start immediately with the current reader", "fallback_executor": "tech-lead",
    }
    d.update(over)
    return d


UNDECLARED = object()  # sentinel: ask the policy to treat the declared case ids as unknown


def declared_cases(queue):
    """The case ids a `--timing` file would declare for every row this queue doc carries.

    `queue_doc` fabricates one timing row per candidate, as a file with an explicit #86 case for
    each of them produces. A test that wants a row the file did NOT declare (the default the
    binary synthesizes) passes a narrower `timing_cases`.
    """
    return [row.get("id") for row in ((queue.get("timing") or {}).get("decisions") or [])]


def select(queue, mapping, *, now=NOW, reconcile=None, pause=None, parent=None,
           started=None, state=None, events=None, mapping_gaps=None, timing_error="", model="sonnet",
           timing_cases=UNDECLARED):
    result = policy.select(
        queue, timing_error, mapping,
        mapping_gaps if mapping_gaps is not None else (policy.validate_mapping(mapping) if mapping else ["no mapping"]),
        {}, reconcile if reconcile is not None else reconcile_doc(), pause or {"paused": False},
        parent or {"match": True}, started or {}, state if state is not None else policy.empty_deferral_state(),
        events or [], now, model=model,
        timing_cases=declared_cases(queue) if timing_cases is UNDECLARED else timing_cases,
    )
    return result


def by_id(decision, candidate_id):
    return next((r for r in decision["evaluated"] if r.get("candidate_id") == candidate_id), None)


# --- pure policy tests ---------------------------------------------------------------------------


class SelectionTest(unittest.TestCase):
    def test_first_deferred_next_eligible_selected_with_reason_and_exploration_kept(self):
        q = queue_doc([
            ("Q-1", "wait", "ranked", wait_case()),
            ("Q-2", "now", "exploration", {"authorization": "granted"}),
        ])
        m = mapping_doc(
            candidate_entry("cand_a", "Q-1", deferral=default_deferral()),
            candidate_entry("cand_b", "Q-2"),
        )
        d = select(q, m)
        self.assertEqual(d["outcome"], "selected")
        self.assertEqual(d["selected"]["candidate_id"], "cand_b")
        self.assertEqual(d["selected"]["slot"], "exploration")
        self.assertEqual(d["selected"]["via"], "now")
        skipped = {s["candidate_id"]: s for s in d["skipped"]}
        self.assertEqual(skipped["cand_a"]["reason"], "wait")
        self.assertEqual(skipped["cand_a"]["decision"], "wait")
        self.assertIn("next_review", skipped["cand_a"])
        self.assertEqual(skipped["cand_a"]["next_review"]["owner"], "rsi-owner")
        self.assertEqual(skipped["cand_a"]["next_review"]["signal"], "upstream note")
        self.assertEqual(skipped["cand_a"]["next_review"]["at"], "2026-12-23T09:00:00Z")
        self.assertTrue(d["exploration_slot_preserved"])
        # The deferred candidate has a valid RSI-014 deferral record in the persisted state.
        did = d["evaluated"][0]["deferral"]["deferral_id"]
        self.assertIn(did, d["skipped"][0]["deferral"]["deferral_id"])

    def test_all_deferred_ends_scheduling_with_next_review_signal_owner(self):
        q = queue_doc([
            ("Q-1", "wait", "ranked", wait_case(review_at="2026-12-23T09:00:00Z", owner="alice",
                                                trigger="upstream release", fallback="build now")),
            ("Q-2", "wait", "exploration", wait_case(review_at="2026-12-24T09:00:00Z", owner="bob",
                                                     trigger="customer reply", fallback="ship now")),
        ])
        m = mapping_doc(
            candidate_entry("cand_a", "Q-1", deferral=default_deferral(owner="alice", fallback="build now")),
            candidate_entry("cand_b", "Q-2", deferral=default_deferral(owner="bob", fallback="ship now")),
        )
        state = policy.empty_deferral_state()
        d = select(q, m, state=state)
        self.assertEqual(d["outcome"], "deferred_this_round")
        self.assertIsNone(d["selected"])
        self.assertEqual(d["next_review"]["at"], "2026-12-23T09:00:00Z")
        self.assertEqual(d["next_review"]["owner"], "alice")
        self.assertEqual(d["next_review"]["signal"], "upstream release")
        self.assertEqual(d["next_review"]["fallback"], "build now")
        self.assertEqual(sorted(d["next_review"]["waiting_candidates"]), ["cand_a", "cand_b"])
        # Both deferrals were created in the RSI-014 engine state; none is reserved.
        self.assertEqual(len(state["engine"]["deferrals"]), 2)
        self.assertEqual(state["engine"]["tasks"], [])

    def test_missing_mapping_and_key_evidence_are_refused_never_allowed(self):
        q = queue_doc([("Q-1", "now", "ranked", {})])
        d = select(q, None, mapping_gaps=["mapping: no mapping file given (--timing-map)"])
        self.assertNotEqual(d["outcome"], "selected")
        self.assertIn(d["outcome"], ("missing_evidence", "missing_mapping"))
        self.assertIsNone(d["selected"])
        self.assertTrue(any(s["reason"] == "missing_mapping" for s in d["skipped"]))
        # A mapped candidate with a missing timing case is refused, not allowed; the next
        # eligible candidate with a full timing decision may still be selected.
        q2 = queue_doc([("Q-1", "now", "ranked", {}), ("Q-2", "now", "ranked", {})])
        m = mapping_doc(candidate_entry("cand_a", "Q-1"), candidate_entry("cand_b", "Q-2"))
        q2["timing"]["decisions"] = [r for r in q2["timing"]["decisions"] if r["id"] != "Q-1"]
        d2 = select(q2, m)
        row = by_id(d2, "cand_a")
        self.assertEqual(row["reason"], "missing_timing_case")
        self.assertEqual(d2["selected"]["candidate_id"], "cand_b")
        # When the only mapped candidate has no timing decision, nothing is selected.
        q2b = queue_doc([("Q-1", "now", "ranked", {})])
        q2b["timing"]["decisions"] = []
        d2b = select(q2b, mapping_doc(candidate_entry("cand_a", "Q-1")))
        self.assertEqual(d2b["outcome"], "missing_evidence")
        self.assertIsNone(d2b["selected"])
        # A queue entry without a mapping is named as missing_mapping.
        q3 = queue_doc([("Q-1", "now", "ranked", {}), ("Q-2", "now", "ranked", {})])
        m3 = mapping_doc(candidate_entry("cand_a", "Q-1"))
        d3 = select(q3, m3)
        self.assertEqual(d3["outcome"], "selected")  # cand_a allowed; Q-2 is named as skipped
        self.assertTrue(any(s.get("queue_id") == "Q-2" and s["reason"] == "missing_mapping" for s in d3["skipped"]))
        # Only an unmapped queue entry: nothing eligible, missing_mapping.
        q4 = queue_doc([("Q-9", "now", "ranked", {})])
        d4 = select(q4, m3)
        self.assertIsNone(d4["selected"])
        self.assertIn(d4["outcome"], ("missing_mapping", "missing_evidence"))

    def test_a_mapping_cannot_borrow_another_candidates_timing_decision(self):
        # Candidate A waits, candidate B may start now. A's mapping points its timing_case_id at
        # B's case: that is B's #86 decision, not A's, and it must not start A.
        q = queue_doc([
            ("Q-1", "wait", "ranked", wait_case()),
            ("Q-2", "now", "exploration", {}),
        ])
        borrow = mapping_doc(candidate_entry("cand_a", "Q-1", deferral=default_deferral()))
        borrow["candidates"][0]["timing_case_id"] = "Q-2"
        gaps = policy.validate_mapping(borrow)
        self.assertTrue(any("timing_case_id" in g for g in gaps), gaps)
        d = select(q, borrow)
        self.assertNotEqual(d["outcome"], "selected")
        self.assertIsNone(d["selected"])
        # Even with the mapping gaps suppressed, the policy itself refuses the borrowed case.
        d2 = select(q, borrow, mapping_gaps=[])
        self.assertIsNone(d2["selected"])
        self.assertEqual(by_id(d2, "cand_a")["reason"], "borrowed_timing_case")
        self.assertEqual(d2["outcome"], "missing_evidence")
        # A timing_case_id equal to the candidate's own queue id is fine.
        same = mapping_doc(candidate_entry("cand_b", "Q-2"))
        same["candidates"][0]["timing_case_id"] = "Q-2"
        self.assertEqual(policy.validate_mapping(same), [])
        self.assertEqual(select(q, same)["selected"]["candidate_id"], "cand_b")
        # A standalone external:* case may differ from the queue id, but never be another mapped
        # candidate's queue id.
        ext = mapping_doc(candidate_entry("cand_b", "Q-2"), candidate_entry("cand_c", "external:study-1"))
        ext["candidates"][1]["timing_case_id"] = "external:study-1"
        self.assertEqual(policy.validate_mapping(ext), [])
        stolen = mapping_doc(candidate_entry("cand_b", "external:study-1"),
                             candidate_entry("cand_c", "external:study-2"))
        stolen["candidates"][1]["timing_case_id"] = "external:study-1"
        self.assertTrue(any("another mapped candidate" in g for g in policy.validate_mapping(stolen)))

    def test_a_default_decision_synthesized_by_the_binary_is_not_evidence(self):
        # `evolve queue --timing FILE --json` prints a row for every queue entry; for an entry
        # with no case in the file the binary synthesizes `Case::default()` (owner_review / "no
        # demonstrated advantage"). The policy refuses it by name instead of reading it.
        q = queue_doc([("Q-1", "now", "ranked", {}), ("Q-2", "owner_review", "ranked",
                                                      {"reason": "no demonstrated advantage",
                                                       "authorization": "unknown"})])
        m = mapping_doc(candidate_entry("cand_a", "Q-1"), candidate_entry("cand_b", "Q-2"))
        d = select(q, m, timing_cases=["Q-1"])
        row = by_id(d, "cand_b")
        self.assertEqual(row["reason"], "missing_timing_case")
        self.assertEqual(row["decision"], "refuse")
        self.assertEqual(row["timing_case_source"], "synthesized_default")
        self.assertIn("no explicit #86 case", row["detail"])
        self.assertEqual(d["checks"]["timing_cases_declared"], ["Q-1"])
        # The candidate with a real case still starts; the synthesized one never does.
        self.assertEqual(d["selected"]["candidate_id"], "cand_a")
        # With only the synthesized row mapped, nothing is selected and nothing defaults to allow
        # or to owner_review.
        only = select(q, mapping_doc(candidate_entry("cand_b", "Q-2")), timing_cases=["Q-1"])
        self.assertIsNone(only["selected"])
        self.assertEqual(only["outcome"], "missing_evidence")
        self.assertEqual(by_id(only, "cand_b")["reason"], "missing_timing_case")
        # A caller that cannot say which cases are explicit is warned, never silently trusted.
        unknown = select(q, m, timing_cases=policy.explicit_case_ids({"as_of": NOW}))
        self.assertIn("timing_cases_not_declared", unknown["warnings"])
        self.assertIsNone(unknown["checks"]["timing_cases_declared"])

    def test_an_unreadable_ledger_is_missing_key_evidence_not_replay_only(self):
        q = queue_doc([("Q-1", "now", "ranked", {})])
        m = mapping_doc(candidate_entry("cand_a", "Q-1"))
        for broken in ({"error": "exit 2"}, {"error": "economics reconcile: unknown round"}):
            d = select(q, m, reconcile=broken)
            row = by_id(d, "cand_a")
            self.assertIsNone(d["selected"], broken)
            self.assertEqual(row["reason"], "missing_key_evidence", broken)
            self.assertIn(broken["error"], row["detail"])
            self.assertEqual(d["outcome"], "missing_evidence")
            self.assertNotIn("replay-only", row["detail"])
            self.assertEqual(d["checks"]["budget"]["reconcile_error"], broken["error"])
        # A round that really declares no caps is still the replay-only condition.
        d = select(q, m, reconcile=reconcile_doc(capped=False))
        self.assertEqual(d["outcome"], "offline_only")
        self.assertEqual(d["checks"]["budget"]["reconcile_error"], "")

    def test_timing_error_is_reported_and_never_defaults_to_allow(self):
        q = queue_doc([])
        m = mapping_doc(candidate_entry("cand_a", "Q-1"))
        d = select(q, m, timing_error="no --timing FILE given")
        self.assertEqual(d["outcome"], "no_candidate")
        self.assertIsNone(d["selected"])
        self.assertEqual(d["checks"]["timing_error"], "no --timing FILE given")

    def test_four_outcomes_are_distinguished(self):
        m = mapping_doc(candidate_entry("cand_a", "Q-1", deferral=default_deferral()))
        deferred = select(queue_doc([("Q-1", "wait", "ranked", wait_case())]), m)
        self.assertEqual(deferred["outcome"], "deferred_this_round")
        none = select(queue_doc([]), m)
        self.assertEqual(none["outcome"], "no_candidate")
        budget = select(queue_doc([("Q-1", "now", "ranked", {})]), m,
                        reconcile=reconcile_doc(committed_tokens=20000))
        self.assertEqual(budget["outcome"], "budget_insufficient")
        self.assertEqual(by_id(budget, "cand_a")["reason"], "budget_insufficient")
        pause = select(queue_doc([("Q-1", "now", "ranked", {})]), m, pause={"paused": True, "reason": "PAUSE file"})
        self.assertEqual(pause["outcome"], "human_pause")
        self.assertIsNone(pause["selected"])
        self.assertNotIn("skipped", pause["skipped"])

    def test_authorization_required_and_unknown_never_dispatch(self):
        for auth, reason in (("required", "authorization_required"), ("unknown", "authorization_unknown")):
            q = queue_doc([("Q-1", "now", "ranked", {"authorization": auth})])
            m = mapping_doc(candidate_entry("cand_a", "Q-1", auth=auth))
            d = select(q, m)
            self.assertIsNone(d["selected"], auth)
            self.assertEqual(by_id(d, "cand_a")["reason"], reason)
            self.assertIn(d["outcome"], ("authorization_required", "no_eligible_candidate", "missing_evidence"))
        # Timing row authorization is used when the mapping omits it.
        q = queue_doc([("Q-1", "now", "ranked", {"authorization": "required"})])
        m = mapping_doc(candidate_entry("cand_a", "Q-1"))
        m["candidates"][0].pop("authorization")
        d = select(q, m)
        self.assertIsNone(d["selected"])
        self.assertEqual(by_id(d, "cand_a")["reason"], "authorization_required")

    def test_a_mapping_cannot_grant_what_the_timing_decision_does_not(self):
        for auth, reason in (("required", "authorization_required"), ("unknown", "authorization_unknown")):
            q = queue_doc([("Q-1", "now", "ranked", {"authorization": auth})])
            d = select(q, mapping_doc(candidate_entry("cand_a", "Q-1", auth="granted")))
            self.assertIsNone(d["selected"], auth)
            self.assertEqual(by_id(d, "cand_a")["reason"], reason)

    def test_the_parents_suggestion_is_first_among_the_eligible(self):
        m = mapping_doc(candidate_entry("cand_a", "Q-1", hypothesis="ha"),
                        candidate_entry("cand_b", "Q-2", hypothesis="hb"))
        parent = {"parent": "r0", "match": False, "parent_next_hypothesis": "hb"}
        d = select(queue_doc([("Q-1", "now", "ranked", {}), ("Q-2", "now", "exploration", {})]), m, parent=parent)
        self.assertEqual(d["selected"]["candidate_id"], "cand_b")
        self.assertTrue(d["selected"]["parent_suggested"])
        self.assertNotIn("parent_hypothesis_mismatch", d["warnings"])
        # A suggestion does not lift a stop: the next eligible one starts, and the mismatch is reported.
        d = select(queue_doc([("Q-1", "now", "ranked", {}), ("Q-2", "stop", "exploration", {})]), m, parent=parent)
        self.assertEqual(d["selected"]["candidate_id"], "cand_a")
        self.assertIn("parent_hypothesis_mismatch", d["warnings"])

    def test_no_absolute_caps_allows_offline_only_never_paid_dispatch(self):
        m = mapping_doc(candidate_entry("cand_a", "Q-1"))
        q = queue_doc([("Q-1", "now", "ranked", {})])
        # No caps at all (uncapped round).
        d = select(q, m, reconcile=reconcile_doc(capped=False))
        self.assertEqual(d["outcome"], "offline_only")
        self.assertIsNone(d["selected"])
        self.assertEqual(by_id(d, "cand_a")["reason"], "offline_only")
        # Only a token cap, no cost cap: still replay-only.
        partial = reconcile_doc()
        partial["cost_ceiling_micro"] = None
        partial["sessions"][0]["cost_ceiling_micro"] = None
        d2 = select(q, m, reconcile=partial)
        self.assertEqual(d2["outcome"], "offline_only")
        self.assertIsNone(d2["selected"])

    def test_parent_suggestion_mismatch_is_reported(self):
        m = mapping_doc(candidate_entry("cand_a", "Q-1"))
        q = queue_doc([("Q-1", "now", "ranked", {})])
        d = select(q, m, parent={"parent": "r1", "match": False, "parent_next_hypothesis": "other"})
        self.assertEqual(d["outcome"], "selected")
        self.assertIn("parent_hypothesis_mismatch", d["warnings"])
        self.assertFalse(d["checks"]["parent"]["match"])

    def test_recheck_due_without_change_does_not_rerun_and_schedules_next_review(self):
        q = queue_doc([("Q-1", "wait", "ranked", wait_case(review_at="2026-12-23T09:00:00Z"))])
        m = mapping_doc(candidate_entry("cand_a", "Q-1", deferral=default_deferral(
            wait_cap_at="2026-12-30T00:00:00Z", max_reviews=3)))
        state = policy.empty_deferral_state()
        first = select(q, m, now="2026-12-22T10:00:00Z", state=state)
        self.assertEqual(first["outcome"], "deferred_this_round")
        # Time reaches the planned review with no change: one review is recorded, no experiment reruns.
        second = select(q, m, now="2026-12-23T09:00:00Z", state=state)
        self.assertEqual(second["outcome"], "deferred_this_round")
        row = by_id(second, "cand_a")
        self.assertEqual(row["reason"], "wait")
        self.assertEqual(row["review"]["outcome"], "recheck_no_change")
        self.assertFalse(row["review"]["rerun_experiment"])
        self.assertEqual(row["review"]["reviews_used"], 1)
        self.assertGreater(row["next_review"]["at"], "2026-12-23T09:00:00Z")
        self.assertEqual(len(state["engine"]["deferrals"]), 1)

    def test_trigger_met_on_review_releases_candidate_and_starts_once(self):
        q = queue_doc([("Q-1", "wait", "ranked", wait_case())])
        m = mapping_doc(candidate_entry("cand_a", "Q-1", deferral=default_deferral()))
        state = policy.empty_deferral_state()
        select(q, m, now="2026-12-22T10:00:00Z", state=state)
        events = [{"at": "2026-12-23T08:00:00Z", "event_id": "ev-1", "kind": "signal",
                   "candidate_id": "cand_a", "signal_kind": "relevant_change",
                   "detail": "upstream release arrived"}]
        # The signal makes the next review due immediately; the review sees the trigger met.
        review = [{"at": "2026-12-23T08:05:00Z", "event_id": "ev-2", "kind": "review",
                   "candidate_id": "cand_a", "trigger_met": True, "observed": "upstream note seen",
                   "changes": ["upstream note"], "rerun_experiment": False}]
        d = select(q, m, now="2026-12-23T08:05:00Z", state=state, events=events + review)
        self.assertEqual(d["outcome"], "selected")
        self.assertEqual(d["selected"]["candidate_id"], "cand_a")
        self.assertIn(d["selected"]["via"], ("re_review", "wait"))
        self.assertEqual(by_id(d, "cand_a")["deferral"]["state"], "trigger_met")
        # A duplicate event id is deduplicated by the RSI-014 engine, not counted twice.
        again = select(q, m, now="2026-12-23T08:05:00Z", state=state, events=events + review)
        self.assertEqual(again["events_applied"][-1]["outcome"] if again["events_applied"] else "duplicate", "duplicate")

    def test_expiry_hands_off_to_fallback_executor_not_auto_start(self):
        q = queue_doc([("Q-1", "wait", "ranked", wait_case(review_at="2026-12-23T09:00:00Z"))])
        m = mapping_doc(candidate_entry("cand_a", "Q-1", deferral=default_deferral(
            wait_cap_at="2026-12-23T12:00:00Z", max_reviews=3)))
        state = policy.empty_deferral_state()
        select(q, m, now="2026-12-22T10:00:00Z", state=state)
        # Past the wait cap: expired_overdue, handed to the fallback executor; the timing row is
        # still wait, and the policy does not auto-start.
        d = select(q, m, now="2026-12-23T13:00:00Z", state=state)
        self.assertEqual(d["outcome"], "expired_requires_owner")
        self.assertIsNone(d["selected"])
        row = by_id(d, "cand_a")
        self.assertEqual(row["reason"], "expired_overdue")
        self.assertIn("wait_cap_reached", row["fallback"]["expired_reasons"])
        self.assertEqual(row["fallback"]["executor"], "tech-lead")
        self.assertEqual(row["next_review"]["owner"], "rsi-owner")
        self.assertEqual(row["next_review"]["fallback_executor"], "tech-lead")
        # An expired deferral has no next review: the hand-off is reported instead, and no
        # reported review time is ever before `now`.
        self.assertIsNone(row["next_review"]["at"])
        self.assertIsNone(row["deferral"]["next_review_at"])
        self.assertEqual(row["next_review"]["expired_at"], "2026-12-23T12:00:00Z")
        self.assertEqual(row["next_review"]["overdue_by_seconds"], 3600)
        self.assertEqual(row["next_review"]["stale_review_at"], "2026-12-23T09:00:00Z")
        self.assert_no_past_review_time(d, "2026-12-23T13:00:00Z")

    def assert_no_past_review_time(self, decision, now):
        """No review time a scheduling reports may be before `now` (an expired one is a hand-off)."""
        times = []
        for row in decision.get("evaluated", []) + decision.get("skipped", []):
            times.append(((row.get("next_review") or {}).get("at"), row.get("candidate_id")))
            times.append(((row.get("deferral") or {}).get("next_review_at"), row.get("candidate_id")))
            times.append(((row.get("review") or {}).get("next_review_at"), row.get("candidate_id")))
        times.append(((decision.get("next_review") or {}).get("at"), "decision"))
        for at, who in times:
            if at is None:
                continue
            self.assertGreaterEqual(at, now, "%s reports a review time in the past: %s" % (who, at))

    def test_an_expired_deferral_reports_the_handoff_not_a_stale_review_time(self):
        # The auditor's probe: A is deferred on 2026-12-22 with a review on 12-23 and a wait cap
        # on 12-25, then re-evaluated days and weeks later with no new trigger event. The
        # scheduling must never hold out a review date that has gone by.
        q = queue_doc([("Q-1", "wait", "ranked", wait_case(review_at="2026-12-23T09:00:00Z"))])
        m = mapping_doc(candidate_entry("cand_a", "Q-1", deferral=default_deferral(
            wait_cap_at="2026-12-25T00:00:00Z", max_reviews=9, max_cost_micro=1000000)))
        state = policy.empty_deferral_state()
        first = select(q, m, now="2026-12-22T10:00:00Z", state=state)
        self.assertEqual(first["outcome"], "deferred_this_round")
        self.assertEqual(first["next_review"]["at"], "2026-12-23T09:00:00Z")
        for now, overdue in (("2026-12-26T10:00:00Z", 34 * 3600),  # since the 12-25 wait cap
                             ("2027-02-01T10:00:00Z", None)):
            later = copy.deepcopy(state)
            d = select(q, m, now=now, state=later)
            self.assertEqual(d["outcome"], "expired_requires_owner", now)
            self.assertIsNone(d["selected"], now)
            row = by_id(d, "cand_a")
            self.assertEqual(row["reason"], "expired_overdue", now)
            self.assertTrue(row["deferral"]["expired"], now)
            self.assertEqual(row["next_review"]["expired_at"], "2026-12-25T00:00:00Z", now)
            if overdue is not None:
                self.assertEqual(row["next_review"]["overdue_by_seconds"], overdue)
            self.assertIn("no next review", row["detail"])
            # The whole scheduling report, including its top-level next review, is clean.
            self.assertIsNone(d["next_review"]["at"], now)
            self.assertEqual(d["next_review"]["fallback_executor"], "tech-lead")
            self.assert_no_past_review_time(d, now)

    def test_review_allowance_exhausted_expires(self):
        q = queue_doc([("Q-1", "wait", "ranked", wait_case(review_at="2026-12-23T09:00:00Z"))])
        m = mapping_doc(candidate_entry("cand_a", "Q-1", deferral=default_deferral(
            wait_cap_at="2026-12-30T00:00:00Z", max_reviews=1)))
        state = policy.empty_deferral_state()
        select(q, m, now="2026-12-22T10:00:00Z", state=state)
        # The review at 12-23T09:00 finds no change and uses the only allowed review (max_reviews=1):
        # the RSI-014 clock then reports the allowance exhausted -> expired_overdue, handed to the
        # fallback executor; no automatic wait extension and no start.
        d1 = select(q, m, now="2026-12-23T09:00:00Z", state=state)
        self.assertEqual(d1["outcome"], "expired_requires_owner")
        self.assertIsNone(d1["selected"])
        self.assertEqual(by_id(d1, "cand_a")["reason"], "expired_overdue")
        self.assertEqual(by_id(d1, "cand_a")["review"]["reviews_used"], 1)
        self.assertIn("review_allowance_exhausted", by_id(d1, "cand_a")["fallback"]["expired_reasons"])

    def test_duplicate_write_trigger_does_not_add_events_or_double_count(self):
        q = queue_doc([("Q-1", "wait", "ranked", wait_case())])
        m = mapping_doc(candidate_entry("cand_a", "Q-1", deferral=default_deferral()))
        state = policy.empty_deferral_state()
        select(q, m, now="2026-12-22T10:00:00Z", state=state)
        events = [{"at": "2026-12-23T08:00:00Z", "event_id": "sig-1", "kind": "signal",
                   "candidate_id": "cand_a", "signal_kind": "relevant_change"},
                  {"at": "2026-12-23T08:00:00Z", "event_id": "sig-1", "kind": "signal",
                   "candidate_id": "cand_a", "signal_kind": "relevant_change"}]
        d1 = select(q, m, now="2026-12-23T08:00:00Z", state=state, events=events)
        self.assertEqual([a["outcome"] for a in d1["events_applied"]], ["recheck_due_immediately", "duplicate"])
        d2 = select(q, m, now="2026-12-23T08:00:00Z", state=state, events=events)
        self.assertTrue(all(a["outcome"] == "duplicate" for a in d2["events_applied"]))
        # The signal made the review due; the scheduling compared changes, found none, recorded
        # the review and scheduled the next one (no experiment rerun).
        deferral = state["engine"]["deferrals"]["D-rsi015-cand_a"]["record"]
        self.assertEqual(deferral["state"], "strategic_wait")
        self.assertEqual(deferral["reviews_used"], 1)
        self.assertGreater(deferral["next_review_at"], "2026-12-23T08:00:00Z")

    def test_already_started_candidate_is_never_selected_again(self):
        q = queue_doc([("Q-1", "now", "ranked", {})])
        m = mapping_doc(candidate_entry("cand_a", "Q-1"))
        d = select(q, m, started={"cand_a": {"round_id": "r1", "status": "awaiting_owner"}})
        self.assertEqual(d["outcome"], "no_eligible_candidate")
        self.assertIsNone(d["selected"])
        self.assertEqual(by_id(d, "cand_a")["reason"], "already_started")

    def test_mapping_validation_names_gaps(self):
        bad = {"schema": "wrong", "candidates": [
            {"candidate_id": "", "queue_id": "Q-1", "plan": {"patch": "", "hypothesis": "h", "reserve_tokens": 0}},
        ]}
        gaps = policy.validate_mapping(bad)
        self.assertTrue(any(g.startswith("schema:") for g in gaps))
        self.assertTrue(any("candidate_id" in g for g in gaps))
        self.assertTrue(any("plan.patch" in g for g in gaps))
        self.assertTrue(any("reserve_tokens" in g for g in gaps))
        doc = load(ROOT / "schema.json")
        self.assertEqual(doc["$id"], policy.POLICY_SCHEMA)

    def test_pilot_decision_requires_a_registered_cap_and_respects_caps(self):
        pilot = {"question": "Does a short check answer it?", "max_tokens": 16000, "max_cost_micro": 50000,
                 "stop_if": "stop after one check or at either cap"}
        q = queue_doc([("Q-1", "pilot", "ranked", {"pilot": pilot})])
        m = mapping_doc(candidate_entry("cand_a", "Q-1", pilot=pilot, reserve_tokens=15000))
        d = select(q, m)
        self.assertEqual(d["outcome"], "selected")
        self.assertEqual(d["selected"]["via"], "pilot")
        # A plan reserve above the pilot token cap is refused.
        m2 = mapping_doc(candidate_entry("cand_a", "Q-1", pilot=pilot, reserve_tokens=20000))
        d2 = select(q, m2)
        self.assertIsNone(d2["selected"])
        self.assertEqual(by_id(d2, "cand_a")["reason"], "budget_insufficient")
        # A pilot with no max_tokens/max_cost_micro is not a registered experiment: refused.
        q3 = queue_doc([("Q-1", "pilot", "ranked", {"pilot": {"question": "q", "stop_if": "s"}})])
        m3 = mapping_doc(candidate_entry("cand_a", "Q-1", reserve_tokens=1000))
        d3 = select(q3, m3)
        self.assertIsNone(d3["selected"])
        self.assertEqual(by_id(d3, "cand_a")["reason"], "pilot_invalid")

    def test_events_after_now_are_not_applied(self):
        q = queue_doc([("Q-1", "wait", "ranked", wait_case())])
        m = mapping_doc(candidate_entry("cand_a", "Q-1", deferral=default_deferral()))
        state = policy.empty_deferral_state()
        select(q, m, now="2026-12-22T10:00:00Z", state=state)
        events = [{"at": "2026-12-24T08:00:00Z", "event_id": "future", "kind": "signal",
                   "candidate_id": "cand_a", "signal_kind": "relevant_change"}]
        d = select(q, m, now="2026-12-23T08:00:00Z", state=state, events=events)
        self.assertEqual(d["events_applied"], [])
        self.assertEqual(d["outcome"], "deferred_this_round")


# --- loop.py integration tests against the stub harness ------------------------------------------


def git(cwd, *args):
    return subprocess.run(
        ["git", "-C", str(cwd), "-c", "user.name=rsi-015-test", "-c", "user.email=rsi-015-test@example.invalid", *args],
        text=True, capture_output=True, check=True,
    ).stdout.strip()


class LoopPolicyTest(unittest.TestCase):
    maxDiff = None

    def setUp(self):
        self.dir = Path(tempfile.mkdtemp(prefix="rsi015-test-"))
        self.harness_home = self.dir / "harness"
        self.harness_home.mkdir(parents=True)
        self.state_dir = self.dir / "state"
        self.scratch = self.dir / "scratch"
        self.home = self.dir / "home"
        self.home.mkdir()
        self.target = self.dir / "target"
        self.stub_config_path = self.harness_home / "rsi-005-stub.json"
        self.stub_log = self.dir / "stub-calls.jsonl"
        self.fixture_repo = self.dir / "fixture-repo"
        (self.fixture_repo / "rust" / "src").mkdir(parents=True)
        (self.fixture_repo / "rust" / "src" / "brief.rs").write_text("pub fn budget() -> usize {\n    1500\n}\n")
        (self.fixture_repo / "docs").mkdir(parents=True)
        (self.fixture_repo / "docs" / "configuration.md").write_text("# brief\nmax_chars = 1500\n")
        (self.fixture_repo / ".gitignore").write_text("target/\n")
        subprocess.run(["git", "init", "-q", str(self.fixture_repo)], check=True)
        git(self.fixture_repo, "symbolic-ref", "HEAD", "refs/heads/main")
        git(self.fixture_repo, "add", "-A")
        git(self.fixture_repo, "commit", "-q", "-m", "fixture base")
        self.base_sha = git(self.fixture_repo, "rev-parse", "HEAD")
        self.patch_path = self.dir / "fixture.patch"
        self.patch_path.write_text(
            "diff --git a/rust/src/brief.rs b/rust/src/brief.rs\n"
            "--- a/rust/src/brief.rs\n"
            "+++ b/rust/src/brief.rs\n"
            "@@ -1,3 +1,3 @@\n"
            " pub fn budget() -> usize {\n"
            "-    1500\n"
            "+    2000\n"
            " }\n"
            "diff --git a/docs/configuration.md b/docs/configuration.md\n"
            "--- a/docs/configuration.md\n"
            "+++ b/docs/configuration.md\n"
            "@@ -1,2 +1,2 @@\n"
            " # brief\n"
            "-max_chars = 1500\n"
            "+max_chars = 2000\n"
        )
        # A fixed clock for the harness env in stub runs.
        self.now = NOW

    def tearDown(self):
        shutil.rmtree(self.dir, ignore_errors=True)

    def configure_stub(self, **behaviors):
        self.stub_config_path.write_text(json.dumps(behaviors))

    def write_rounds(self, rounds, path=None):
        path = path or (self.dir / "rounds.json")
        path.write_text(json.dumps({
            "schema": "harness.rsi005.rounds/v1",
            "base_sha": self.base_sha,
            "holdout_spec": "experiments/rsi-011/holdout/holdout.json",
            "rsi_dir": "rsi",
            "ledger_model": "sonnet",
            "rounds": rounds,
        }, indent=2))
        return path

    def round_entry(self, round_id="r1", *, parent="rsi-011", hypothesis="h1", budget=None,
                    candidate_id="cand_default", next_hypothesis=None, timing_policy=None,
                    timing_map=None, timing=None, number=1):
        entry = {
            "id": round_id, "number": number, "title": "test round",
            "parent_experiment": parent, "selected_from": "test", "hypothesis": hypothesis,
            "candidate": {
                "key": candidate_id, "id": candidate_id, "patch": str(self.patch_path),
                "allowed_paths": ["rust/src/brief.rs", "rust/src/config.rs", "docs/configuration.md"],
                "hypothesis": hypothesis, "prep": "auto", "reserve_tokens": 15000,
                "proposal_usage": {"input": 12000, "output": 2000, "cache_read": 0, "cache_write": 0},
            },
            "budget": budget if budget is not None else {"tokens": 60000, "cost_usd": 0.60},
            "compare": {"runs": 2, "reserve_tokens": 15000, "expectation": {"item": "task_done", "direction": "up"}},
            "next_hypothesis": next_hypothesis or {"accepted": "n1", "rejected": "n1"},
        }
        if timing_policy:
            entry["timing_policy"] = timing_policy
        if timing_map:
            entry["timing_map"] = str(timing_map)
        if timing:
            entry["timing"] = str(timing)
        return entry

    def run_loop(self, rounds_config, round_id, *extra, state_dir=None):
        env = os.environ.copy()
        env["HARNESS_HOME"] = str(self.harness_home)
        env["RSI005_STUB_ARMS"] = "1"
        env["RSI005_STUB_LOG"] = str(self.stub_log)
        env.pop("HARNESS_NOW", None)
        proc = subprocess.run(
            [
                sys.executable, str(LOOP), "run",
                "--round", round_id,
                "--config", str(rounds_config),
                "--state-dir", str(state_dir or self.state_dir),
                "--scratch", str(self.scratch),
                "--home", str(self.home),
                "--repo", str(self.fixture_repo),
                "--harness", str(STUB),
                "--target-dir", str(self.target),
                *extra,
            ],
            env=env, text=True, capture_output=True, timeout=HANG_SECONDS,
        )
        return proc.returncode, proc.stdout, proc.stderr

    def state(self, round_id, state_dir=None):
        return json.loads(((state_dir or self.state_dir) / f"{round_id}.json").read_text())

    def store(self):
        return json.loads((self.harness_home / "stub-store.json").read_text())

    def stub_argv(self):
        out = []
        if not self.stub_log.is_file():
            return out
        for line in self.stub_log.read_text().splitlines():
            argv = json.loads(line)["argv"]
            clean = []
            i = 0
            while i < len(argv):
                if argv[i] == "-C" and i + 1 < len(argv):
                    i += 2
                    continue
                clean.append(argv[i])
                i += 1
            out.append(clean)
        return out

    def reserves(self, round_id=None):
        rows = [a for a in self.stub_argv() if a[:2] == ["economics", "reserve"]]
        if round_id:
            rows = [a for a in rows if a[a.index("--round") + 1] == f"econ-{round_id}" or
                    a[a.index("--run") + 1] == round_id]
        return rows

    def write_json(self, name, doc):
        path = self.dir / name
        path.write_text(json.dumps(doc, indent=2))
        return path

    def write_timing(self, queue, *, name="timing.json", as_of=NOW):
        """A `--timing` file that declares an explicit #86 case for every row in `queue`.

        The stub prints the `queue_timing` snapshot whatever the file holds, but the policy reads
        the file for the case ids the operator actually decided: a row with no case there is a
        default the binary synthesized, and is refused instead of read as a decision.
        """
        return self.write_json(name, {"as_of": as_of, "cases": [{"id": qid} for qid in declared_cases(queue)]})

    def make_candidate_queue(self, *spec):
        """A stub queue snapshot + mapping for candidates with the local fixture patch."""
        cases, entries = [], []
        for item in spec:
            cases.append((item["queue_id"], item["decision"], item.get("slot", "ranked"), item.get("case", {})))
            entries.append(candidate_entry(
                item["candidate_id"], item["queue_id"], auth=item.get("auth", "granted"),
                patch=str(self.patch_path), deferral=item.get("deferral"), pilot=item.get("pilot"),
                hypothesis=item.get("hypothesis", "h"),
                reserve_tokens=item.get("reserve_tokens", 15000),
                proposal_usage=item.get("proposal_usage"),
                pilot_stop_after_step=item.get("pilot_stop_after_step"),
            ))
        return queue_doc(cases), mapping_doc(*entries)

    # --- OFF path: byte-identical to the original #22 loop ---------------------------------------

    def test_policy_off_reproduces_original_path_unchanged(self):
        config = self.write_rounds([self.round_entry("r1", hypothesis="h1")])
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 0, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "awaiting_owner")
        self.assertNotIn("timing_policy", state)
        self.assertNotIn("timing_decision", state)
        self.assertNotIn("selected_candidate", state)
        self.assertNotIn("scheduling", state)
        self.assertEqual(state["steps"]["select"]["result"]["queue_command_exit"], 0)
        self.assertFalse(state["steps"]["select"]["result"].get("timing_policy"))
        self.assertNotIn("skipped_candidates", state["steps"]["select"]["result"])
        self.assertFalse((self.state_dir / "deferrals.json").exists())
        self.assertFalse((self.state_dir / "started.json").exists())
        # Only two economics calls: candidate + compare; no scheduling call.
        calls = self.store()["calls"]["econ-r1"]
        self.assertEqual(sorted(calls), ["r1:candidate", "r1:compare"])
        # No timing call was made at all (the stub's --timing path is never hit).
        self.assertFalse(any("--timing" in a for a in self.stub_argv()))
        # Explicit --timing-policy off (and a map/profile present) is still the original path.
        config_off = self.write_rounds(
            [self.round_entry("r1", hypothesis="h1", timing_policy="off")], path=self.dir / "rounds-off.json")
        other = self.dir / "state-off"
        code, out, err = self.run_loop(config_off, "r1", "--timing-policy", "off", state_dir=other)
        self.assertEqual(code, 0, out + err)
        state2 = self.state("r1", state_dir=other)
        self.assertEqual(state2["status"], "awaiting_owner")
        self.assertEqual(sorted(self.store()["calls"]["econ-r1"]), ["r1:candidate", "r1:compare"])
        self.assertNotIn("timing_decision", state2)

    def test_policy_on_is_switchable_by_round_definition_or_flag(self):
        q, m = self.make_candidate_queue(
            {"candidate_id": "cand_a", "queue_id": "Q-1", "decision": "now"})
        self.configure_stub(queue_timing=q)
        timing = self.write_timing(q)
        mp = self.write_json("map.json", m)
        # Via round definition `timing_policy: on`.
        config = self.write_rounds([self.round_entry("r1", hypothesis="h1", timing_policy="on",
                                                     timing_map=mp, timing=timing)])
        code, out, err = self.run_loop(config, "r1", "--now", NOW)
        self.assertEqual(code, 0, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "awaiting_owner")
        self.assertEqual(state["timing_policy"], "on")
        self.assertEqual(state["selected_candidate"]["candidate_id"], "cand_a")
        self.assertEqual(state["steps"]["select"]["result"]["timing_policy"], "on")
        self.assertTrue((self.state_dir / "deferrals.json").is_file())
        self.assertTrue((self.state_dir / "started.json").is_file())
        self.assertEqual(sorted(self.store()["calls"]["econ-r1"]), ["r1:candidate", "r1:compare"])

    # --- selection semantics in the real loop -----------------------------------------------------

    def test_deferred_first_candidate_skipped_next_starts_and_nothing_reserved_for_it(self):
        q, m = self.make_candidate_queue(
            {"candidate_id": "cand_a", "queue_id": "Q-1", "decision": "wait", "slot": "ranked",
             "deferral": default_deferral(), "case": wait_case()},
            {"candidate_id": "cand_b", "queue_id": "Q-2", "decision": "now", "slot": "exploration"},
        )
        self.configure_stub(queue_timing=q)
        timing = self.write_timing(q)
        mp = self.write_json("map.json", m)
        config = self.write_rounds([self.round_entry("r1", hypothesis="h1")])
        code, out, err = self.run_loop(config, "r1", "--timing-policy", "on", "--timing", str(timing),
                                       "--timing-map", str(mp), "--now", NOW)
        self.assertEqual(code, 0, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "awaiting_owner")
        self.assertEqual(state["candidate_id"], "cand_b")
        self.assertEqual(state["selected_candidate"]["slot"], "exploration")
        self.assertEqual(state["candidate_id"], state["steps"]["candidate"]["result"]["candidate_id"])
        skipped = {s["candidate_id"]: s for s in state["skipped_candidates"]}
        self.assertEqual(skipped["cand_a"]["reason"], "wait")
        self.assertEqual(skipped["cand_a"]["next_review"]["owner"], "rsi-owner")
        # Nothing was reserved, built or settled for the deferred candidate: only cand_b's calls.
        calls = self.store()["calls"]["econ-r1"]
        self.assertEqual(sorted(calls), ["r1:candidate", "r1:compare"])
        for call in calls.values():
            self.assertEqual(call["candidate"], "cand_b")
        builds = state["steps"]["compare"]["result"]["builds"]
        self.assertIn("candidate", builds)
        # The deferred candidate has a persisted valid blank #88 deferral, not a task.
        deferrals = json.loads((self.state_dir / "deferrals.json").read_text())
        self.assertIn("D-rsi015-cand_a", deferrals["engine"]["deferrals"])
        self.assertEqual(deferrals["engine"]["deferrals"]["D-rsi015-cand_a"]["record"]["state"], "strategic_wait")

    def test_all_deferred_ends_scheduling_normally_without_reserve_or_task_work(self):
        q, m = self.make_candidate_queue(
            {"candidate_id": "cand_a", "queue_id": "Q-1", "decision": "wait", "slot": "ranked",
             "deferral": default_deferral(), "case": wait_case()},
            {"candidate_id": "cand_b", "queue_id": "Q-2", "decision": "wait", "slot": "exploration",
             "deferral": default_deferral(owner="bob"), "case": wait_case(owner="bob")},
        )
        self.configure_stub(queue_timing=q)
        timing = self.write_timing(q)
        mp = self.write_json("map.json", m)
        config = self.write_rounds([self.round_entry("r1", hypothesis="h1")])
        code, out, err = self.run_loop(config, "r1", "--timing-policy", "on", "--timing", str(timing),
                                       "--timing-map", str(mp), "--now", NOW)
        self.assertEqual(code, 0, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "scheduled_deferred_this_round")
        self.assertEqual(state["scheduling"]["outcome"], "deferred_this_round")
        self.assertEqual(state["scheduling"]["next_review"]["at"], "2026-12-23T09:00:00Z")
        self.assertEqual(state["scheduling"]["next_review"]["owner"], "rsi-009-owner" if False else "rsi-owner")
        self.assertEqual(state["scheduling"]["next_review"]["signal"], "upstream note")
        # A scheduling end is not terminal: the next trigger re-evaluates at the selection step.
        self.assertEqual(state["resume_from"], "select")
        self.assertNotIn(state["status"], ("awaiting_owner", "stopped_no_qualified_candidate", "stopped_budget", "error"))
        # No candidate step ran, nothing reserved or held, no experiment slot consumed (candidate
        # key not in started.json), and the task was NOT blocked (normal end).
        self.assertNotIn("candidate", state["steps"])
        self.assertEqual(self.reserves(), [])
        self.assertEqual(self.store().get("calls", {}).get("econ-r1", {}), {})
        self.assertFalse((self.state_dir / "started.json").exists())
        task = next(iter(self.store()["tasks"].values()))
        self.assertEqual(task["state"], "active")
        self.assertIn("next review: 2026-12-23T09:00:00Z owner=rsi-owner signal=upstream note", out)

    def test_no_candidate_and_budget_and_pause_are_distinct_in_the_loop(self):
        # 1. no candidate: the real queue is empty.
        q_empty = queue_doc([])
        self.configure_stub(queue_timing=q_empty)
        m = mapping_doc(candidate_entry("cand_a", "Q-1", patch=str(self.patch_path)))
        timing = self.write_timing(q_empty)
        mp = self.write_json("map.json", m)
        config = self.write_rounds([self.round_entry("r1", hypothesis="h1")])
        code, out, err = self.run_loop(config, "r1", "--timing-policy", "on", "--timing", str(timing),
                                       "--timing-map", str(mp), "--now", NOW)
        self.assertEqual(code, 0, out + err)
        self.assertEqual(self.state("r1")["status"], "scheduled_no_candidate")
        # 2. budget insufficient: the rsi share is too small for the mapped reserve.
        q, m2 = self.make_candidate_queue(
            {"candidate_id": "cand_a", "queue_id": "Q-1", "decision": "now", "reserve_tokens": 15000})
        self.configure_stub(queue_timing=q)
        mp2 = self.write_json("map2.json", m2)
        timing_q1 = self.write_timing(q, name="timing-q1.json")  # an explicit #86 case for Q-1
        tight = {"tokens": 20000, "cost_usd": 0.2}  # rsi share 10,000 tokens < 15,000
        config = self.write_rounds([self.round_entry("r2", hypothesis="h1", budget=tight)])
        code, out, err = self.run_loop(config, "r2", "--timing-policy", "on", "--timing", str(timing_q1),
                                       "--timing-map", str(mp2), "--now", NOW)
        self.assertEqual(code, 0, out + err)
        state = self.state("r2")
        self.assertEqual(state["status"], "scheduled_budget_insufficient")
        self.assertEqual(self.reserves("r2"), [])
        self.assertEqual(self.store()["calls"].get("econ-r2", {}), {})
        # 3. human pause: PAUSE file stops before candidate; distinct status.
        (self.state_dir / "PAUSE").write_text("hold before candidate")
        config = self.write_rounds([self.round_entry("r3", hypothesis="h1")])
        m3 = mapping_doc(candidate_entry("cand_a", "Q-1", patch=str(self.patch_path)))
        mp3 = self.write_json("map3.json", m3)
        code, out, err = self.run_loop(config, "r3", "--timing-policy", "on", "--timing", str(timing_q1),
                                       "--timing-map", str(mp3), "--now", NOW)
        self.assertEqual(code, 2, out + err)
        state2 = self.state("r3")
        self.assertEqual(state2["status"], "scheduled_human_pause")
        self.assertEqual(self.reserves("r3"), [])
        (self.state_dir / "PAUSE").unlink()

    def test_missing_mapping_or_evidence_refused_before_any_reserve(self):
        q, m = self.make_candidate_queue(
            {"candidate_id": "cand_a", "queue_id": "Q-1", "decision": "now"})
        self.configure_stub(queue_timing=q)
        timing = self.write_timing(q)
        config = self.write_rounds([self.round_entry("r1", hypothesis="h1")])
        # No --timing-map at all.
        code, out, err = self.run_loop(config, "r1", "--timing-policy", "on", "--timing", str(timing),
                                       "--now", NOW)
        self.assertEqual(code, 0, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "scheduled_missing_mapping")
        self.assertEqual(self.reserves("r1"), [])
        self.assertEqual(self.store()["calls"]["econ-r1"], {})
        self.assertIn("missing", json.dumps(state["timing_decision"]).lower())
        # Missing --timing FILE (no #86 decision to read): refused, never allowed.
        mp = self.write_json("map.json", m)
        config = self.write_rounds([self.round_entry("r2", hypothesis="h1")])
        code, out, err = self.run_loop(config, "r2", "--timing-policy", "on", "--timing-map", str(mp),
                                       "--now", NOW)
        self.assertEqual(code, 0, out + err)
        state2 = self.state("r2")
        self.assertIn(state2["status"], ("scheduled_missing_evidence", "scheduled_no_candidate"))
        self.assertEqual(self.reserves("r2"), [])
        # A --timing file that declares no case for this queue entry: the queue output still
        # carries a decision (the binary synthesizes a default), but the loop refuses it and
        # reserves nothing.
        empty = self.write_json("timing-empty.json", {"as_of": NOW, "cases": []})
        config = self.write_rounds([self.round_entry("r3", hypothesis="h1")])
        code, out, err = self.run_loop(config, "r3", "--timing-policy", "on", "--timing", str(empty),
                                       "--timing-map", str(mp), "--now", NOW)
        self.assertEqual(code, 0, out + err)
        state3 = self.state("r3")
        self.assertEqual(state3["status"], "scheduled_missing_evidence")
        self.assertEqual(
            {x["candidate_id"]: x["reason"] for x in state3["timing_decision"]["skipped"]},
            {"cand_a": "missing_timing_case"})
        self.assertIn("no explicit #86 case", json.dumps(state3["timing_decision"]))
        self.assertEqual(self.reserves("r3"), [])
        self.assertEqual(self.store()["calls"].get("econ-r3", {}), {})

    def test_authorization_required_ends_scheduling_without_dispatch(self):
        q, m = self.make_candidate_queue(
            {"candidate_id": "cand_a", "queue_id": "Q-1", "decision": "now", "auth": "required"})
        self.configure_stub(queue_timing=q)
        timing = self.write_timing(q)
        mp = self.write_json("map.json", m)
        config = self.write_rounds([self.round_entry("r1", hypothesis="h1")])
        code, out, err = self.run_loop(config, "r1", "--timing-policy", "on", "--timing", str(timing),
                                       "--timing-map", str(mp), "--now", NOW)
        self.assertEqual(code, 0, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "scheduled_authorization_required")
        self.assertEqual(self.reserves(), [])
        self.assertEqual(self.store()["calls"]["econ-r1"], {})

    def test_no_absolute_caps_offline_only_never_dispatches_paid_task(self):
        q, m = self.make_candidate_queue(
            {"candidate_id": "cand_a", "queue_id": "Q-1", "decision": "now"})
        self.configure_stub(queue_timing=q)
        timing = self.write_timing(q)
        mp = self.write_json("map.json", m)
        # An uncapped round budget: plan creates a replay-only economics round.
        config = self.write_rounds([self.round_entry("r1", hypothesis="h1", budget={"tokens": 0, "cost_usd": 0})])
        code, out, err = self.run_loop(config, "r1", "--timing-policy", "on", "--timing", str(timing),
                                       "--timing-map", str(mp), "--now", NOW)
        self.assertEqual(code, 0, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "scheduled_offline_only")
        self.assertIsNone(state["selected_candidate"])
        self.assertEqual(self.reserves(), [])
        self.assertEqual(self.store()["calls"]["econ-r1"], {})
        # The round itself was created uncapped (replay-only), not capped.
        budget = self.store()["rounds"]["econ-r1"]
        self.assertFalse(budget["capped"])

    def test_parent_hypothesis_mismatch_is_reported_and_does_not_block(self):
        q, m = self.make_candidate_queue(
            {"candidate_id": "cand_a", "queue_id": "Q-1", "decision": "now"})
        self.configure_stub(queue_timing=q)
        timing = self.write_timing(q)
        mp = self.write_json("map.json", m)
        # Parent state with a different next_hypothesis.
        self.state_dir.mkdir(parents=True, exist_ok=True)
        (self.state_dir / "r1.json").write_text(json.dumps({
            "schema": "harness.rsi005.state/v1", "round_id": "r1", "status": "awaiting_owner",
            "next_hypothesis": "the parent's suggestion", "steps": {}, "result": {"outcome": "accepted"}}))
        config = self.write_rounds([self.round_entry("r2", parent="r1", hypothesis="different hypothesis")])
        code, out, err = self.run_loop(config, "r2", "--timing-policy", "on", "--timing", str(timing),
                                       "--timing-map", str(mp), "--now", NOW)
        self.assertEqual(code, 0, out + err)
        state = self.state("r2")
        sel = state["steps"]["select"]["result"]
        self.assertFalse(sel["parent_next_hypothesis_match"])
        self.assertTrue(sel["parent_hypothesis_warning"])
        self.assertIn("parent_hypothesis_mismatch", sel["warnings"])
        self.assertIn("mismatch", sel["selected_from"])

    # --- crash recovery, duplicate triggers, repeat scheduling ------------------------------------

    def test_crash_after_reserve_resumes_without_double_reserve_or_settle(self):
        q, m = self.make_candidate_queue(
            {"candidate_id": "cand_a", "queue_id": "Q-1", "decision": "now"})
        self.configure_stub(queue_timing=q)
        timing = self.write_timing(q)
        mp = self.write_json("map.json", m)
        config = self.write_rounds([self.round_entry("r1", hypothesis="h1")])
        extra = ["--timing-policy", "on", "--timing", str(timing), "--timing-map", str(mp), "--now", NOW]
        code, out, err = self.run_loop(config, "r1", "--crash-after-reserve", *extra)
        self.assertEqual(code, 75, out + err)
        state = self.state("r1")
        self.assertEqual(state["resume_from"], "candidate")
        self.assertEqual(self.store()["calls"]["econ-r1"]["r1:candidate"]["status"], "reserved")
        self.assertEqual(len(self.reserves("r1")), 1)
        code, out, err = self.run_loop(config, "r1", *extra)
        self.assertEqual(code, 0, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "awaiting_owner")
        self.assertEqual(state["selected_candidate"]["candidate_id"], "cand_a")
        calls = self.store()["calls"]["econ-r1"]
        self.assertEqual(sorted(calls), ["r1:candidate", "r1:compare"])
        self.assertEqual(calls["r1:candidate"]["status"], "settled")
        settles = [a for a in self.stub_argv() if a[:2] == ["economics", "settle"] and a[a.index("--call") + 1] == "r1:candidate"]
        self.assertEqual(len(settles), 1)
        # Duplicate trigger after completion is a no-op.
        snapshot = json.dumps(self.store()["calls"], sort_keys=True)
        code, out, err = self.run_loop(config, "r1", *extra)
        self.assertEqual(code, 0, out + err)
        self.assertIn("duplicate trigger ignored", out)
        self.assertEqual(json.dumps(self.store()["calls"], sort_keys=True), snapshot)

    def test_interrupted_candidate_submission_resumes_without_new_reserve(self):
        q, m = self.make_candidate_queue(
            {"candidate_id": "cand_a", "queue_id": "Q-1", "decision": "now"})
        self.configure_stub(queue_timing=q)
        timing = self.write_timing(q)
        mp = self.write_json("map.json", m)
        config = self.write_rounds([self.round_entry("r1", hypothesis="h1")])
        extra = ["--timing-policy", "on", "--timing", str(timing), "--timing-map", str(mp), "--now", NOW]
        code, out, err = self.run_loop(config, "r1", "--crash-after", "submission", *extra)
        self.assertEqual(code, 75, out + err)
        self.assertEqual(len([a for a in self.reserves("r1") if a[a.index("--call") + 1] == "r1:candidate"]), 1)
        code, out, err = self.run_loop(config, "r1", *extra)
        self.assertEqual(code, 0, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "awaiting_owner")
        self.assertEqual(state["steps"]["candidate"]["result"]["duplicate_submission_avoided"], True)
        self.assertEqual(len([a for a in self.reserves("r1") if a[a.index("--call") + 1] == "r1:candidate"]), 1)
        self.assertEqual(state["candidate_id"], "cand_a")

    # --- pilot ----------------------------------------------------------------------------------

    def test_pilot_runs_only_registered_step_and_stops_at_question_or_cap(self):
        pilot = {"question": "Does the small check answer it?", "max_tokens": 40000, "max_cost_micro": 250000,
                 "stop_if": "stop after one compare or at either cap"}
        q, m = self.make_candidate_queue(
            {"candidate_id": "cand_pilot", "queue_id": "Q-1", "decision": "pilot", "pilot": pilot})
        self.configure_stub(queue_timing=q, compare={"cand_pilot": "candidate-better"})
        timing = self.write_timing(q)
        mp = self.write_json("map.json", m)
        config = self.write_rounds([self.round_entry("r1", hypothesis="h1")])
        code, out, err = self.run_loop(config, "r1", "--timing-policy", "on", "--timing", str(timing),
                                       "--timing-map", str(mp), "--now", NOW)
        self.assertEqual(code, 0, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "pilot_stopped")
        self.assertEqual(state["selected_candidate"]["via"], "pilot")
        self.assertEqual(state["result"]["outcome"], "pilot")
        stop = state["result"]["pilot_stop"]
        self.assertEqual(stop["stop_reason"], "question_answered")
        self.assertEqual(stop["step"], "compare")
        # The pilot stopped after the compare step (its registered stop step): reverify/decide/next
        # never ran, nothing was adopted or merged, no extra paid call was dispatched.
        self.assertNotIn("reverify", state["steps"])
        self.assertNotIn("decide", state["steps"])
        self.assertEqual(sorted(self.store()["calls"]["econ-r1"]), ["r1:candidate", "r1:compare"])
        self.assertLessEqual(stop["spent"]["tokens"], pilot["max_tokens"])
        self.assertLessEqual(stop["spent"]["cost_micro"], pilot["max_cost_micro"])
        self.assertEqual(len(state["pilot_progress"]["steps"]), 2)
        # A retry after the pilot stopped is a duplicate no-op.
        code, out, err = self.run_loop(config, "r1", "--timing-policy", "on", "--timing", str(timing),
                                       "--timing-map", str(mp), "--now", NOW)
        self.assertEqual(code, 0, out + err)
        self.assertIn("duplicate trigger ignored", out)
        self.assertEqual(len(self.store()["calls"]["econ-r1"]), 2)

    def run_pilot(self, compare, *extra, **limits):
        pilot = {"question": "Does it help?", "max_tokens": 100000, "max_cost_micro": 900000,
                 "stop_if": "an answer or a cap", **limits}
        q, m = self.make_candidate_queue(
            {"candidate_id": "cand_pilot", "queue_id": "Q-1", "decision": "pilot", "pilot": pilot})
        self.configure_stub(queue_timing=q, compare={"cand_pilot": compare})
        timing = self.write_timing(q)
        config = self.write_rounds([self.round_entry(
            "r1", hypothesis="h1", budget={"tokens": 300000, "cost_usd": 3.0},
            next_hypothesis={"accepted": "yes", "rejected": "no"})])
        code, out, err = self.run_loop(config, "r1", "--timing-policy", "on", "--timing", str(timing),
                                       "--timing-map", str(self.write_json("map.json", m)), "--now", NOW, *extra)
        return code, out + err, self.state("r1")

    def test_pilot_retries_an_inconclusive_comparison_and_settles_each_attempt(self):
        code, text, state = self.run_pilot(["reverify", "no-difference"], max_attempts=3)
        self.assertEqual(code, 0, text)
        stop = state["result"]["pilot_stop"]
        self.assertEqual((stop["stop_reason"], stop["answer"], stop["attempts"]),
                         ("question_answered", "no-difference", 2))
        calls = self.store()["calls"]["econ-r1"]
        self.assertEqual(sorted(calls), ["r1:candidate", "r1:compare", "r1:compare:2"])
        self.assertTrue(all(call["status"] == "settled" for call in calls.values()))
        self.assertEqual(stop["spent"]["tokens"], sum(call["tokens"] for call in calls.values()))
        self.assertEqual(state["next_hypothesis"], "no")

    def test_pilot_without_an_answer_says_so_and_closes_its_task(self):
        code, text, state = self.run_pilot("reverify")
        self.assertEqual(code, 0, text)
        self.assertEqual(state["result"]["decision"], "attempts_exhausted")
        self.assertEqual(sorted(self.store()["calls"]["econ-r1"]), ["r1:candidate", "r1:compare"])
        self.assertIsNone(state["next_hypothesis"])
        self.assertEqual(state["result"]["task_close"]["done_exit"], 0)

    def test_pilot_retry_never_passes_the_cap(self):
        # 14,000 for the candidate and 13,200 for the first comparison leave less than one reserve.
        code, text, state = self.run_pilot("reverify", max_attempts=5, max_tokens=40000)
        self.assertEqual(code, 0, text)
        self.assertEqual(state["result"]["decision"], "cap_would_be_exceeded")
        self.assertEqual(sorted(self.store()["calls"]["econ-r1"]), ["r1:candidate", "r1:compare"])
        self.assertEqual(state["result"]["task_close"]["done_exit"], 0)

    def test_pilot_resumes_after_a_crash_without_a_second_charge(self):
        for point in (["--crash-after-reserve"], ["--crash-after", "submission"]):
            code, text, _ = self.run_pilot("candidate-better", *point, max_tokens=30000)
            self.assertEqual(code, 75, text)
            code, text, state = self.run_pilot("candidate-better", max_tokens=30000)
            self.assertEqual(code, 0, text)
            self.assertEqual(state["result"]["decision"], "question_answered", point)
            self.assertEqual(sorted(self.store()["calls"]["econ-r1"]), ["r1:candidate", "r1:compare"])
            self.tearDown()
            self.setUp()

    def test_pilot_token_cap_stops_before_a_step_would_exceed_it(self):
        # max_tokens 16,000 covers the candidate reserve (15,000) but not a 15,000 compare reserve
        # after the candidate settled 14,000; the compare reserve is not made.
        pilot = {"question": "Does one step answer it?", "max_tokens": 16000, "max_cost_micro": 250000,
                 "stop_if": "stop at either cap"}
        q, m = self.make_candidate_queue(
            {"candidate_id": "cand_pilot", "queue_id": "Q-1", "decision": "pilot", "pilot": pilot})
        self.configure_stub(queue_timing=q)
        timing = self.write_timing(q)
        mp = self.write_json("map.json", m)
        config = self.write_rounds([self.round_entry("r1", hypothesis="h1")])
        code, out, err = self.run_loop(config, "r1", "--timing-policy", "on", "--timing", str(timing),
                                       "--timing-map", str(mp), "--now", NOW)
        self.assertEqual(code, 0, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "pilot_stopped")
        self.assertEqual(state["result"]["pilot_stop"]["stop_reason"], "cap_would_be_exceeded")
        self.assertEqual(sorted(self.store()["calls"]["econ-r1"]), ["r1:candidate"])
        self.assertEqual(self.store()["calls"]["econ-r1"]["r1:candidate"]["status"], "settled")
        self.assertNotIn("compare", self.store()["calls"]["econ-r1"])
        self.assertEqual(state["cost"]["tokens"], 14000)

    def test_a_zero_spend_pilot_runs_no_step_of_the_plan_and_reserves_nothing(self):
        """Issue #365 end to end: the policy admits a free pilot and the loop runs no paid step.

        The policy returning `zero_spend_pilot` only makes the shape legal to *declare*. This is
        the shape being satisfied: the real loop selects the candidate, reaches the first step, and
        stops without reserving. Before #365 this round never got that far -- the policy refused
        the pilot, so the whole scheduling ended as `scheduled_missing_evidence`, a free check
        filed as missing evidence. `_pilot_may_reserve`'s arithmetic would have refused it too (no
        reserve fits inside a cap of 0), but under the cap's name rather than its own.

        Each assertion, and what would make it fail:

        * the loop exits 0 and the round is `pilot_stopped` -- fails if a free pilot errors or
          leaves the round resumable, i.e. if the shape is declarable but not runnable;
        * `econ-r1` holds no call at all -- fails if any reserve or dispatch was made. This is the
          assertion the issue's accounting argument rests on, and its subject is the ledger the
          stub keeps, not the loop's own summary of itself;
        * the recorded cost is 0 tokens and 0 micro-USD -- fails if the round reports a spend;
        * the stop reason is `zero_spend_pilot` -- fails if the stop is still filed under the cap
          name, which is the one thing here that is new rather than renamed.
        """
        pilot = {"question": "Does recomputing the frozen report answer it?",
                 "max_tokens": 0, "max_cost_micro": 0,
                 "stop_if": "the recomputation shows the parameters cannot produce the outcome"}
        q, m = self.make_candidate_queue(
            {"candidate_id": "cand_pilot", "queue_id": "Q-1", "decision": "pilot", "pilot": pilot})
        self.configure_stub(queue_timing=q)
        timing = self.write_timing(q)
        mp = self.write_json("map.json", m)
        config = self.write_rounds([self.round_entry("r1", hypothesis="h1")])
        code, out, err = self.run_loop(config, "r1", "--timing-policy", "on", "--timing", str(timing),
                                       "--timing-map", str(mp), "--now", NOW)
        self.assertEqual(code, 0, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "pilot_stopped")
        self.assertIsNone(state["resume_from"])
        # The policy did select it: the stop is the pilot's own, not a refusal to schedule.
        self.assertEqual(state["selected_candidate"]["via"], "pilot")
        self.assertEqual(state["selected_candidate"]["pilot"]["max_tokens"], 0)
        # Nothing was reserved or dispatched: the ledger the stub keeps holds no call for a round
        # that a paid pilot would have charged twice (`r1:candidate`, `r1:compare`).
        self.assertEqual(self.store()["calls"].get("econ-r1", {}), {})
        self.assertEqual(self.reserves("r1"), [])
        self.assertEqual((state["cost"]["tokens"], state["cost"]["cost_micro"]), (0, 0))
        # And it is filed under its own name, with the plan step it stopped before.
        stop = state["result"]["pilot_stop"]
        self.assertEqual(stop["stop_reason"], "zero_spend_pilot")
        self.assertEqual(state["result"]["decision"], "zero_spend_pilot")
        self.assertEqual(state["scheduling"]["stop_reason"], "zero_spend_pilot")
        self.assertEqual(stop["step"], "candidate")
        self.assertEqual(stop["reservation"]["status"], "not_reserved")
        self.assertIn("answer the registered question offline", stop["reservation"]["detail"])
        self.assertIn("zero_spend_pilot", out)
        # The question and stop condition it registered are still the pilot's, and its task closed.
        self.assertEqual(state["result"]["pilot"]["question"], pilot["question"])
        self.assertEqual(state["result"]["task_close"]["done_exit"], 0)

    # --- three-scheduling demo on isolated data ---------------------------------------------------

    def test_three_scheduling_demo_a_deferred_b_starts_then_no_redo_then_a_once(self):
        """(1) A deferred, B starts; (2) no new evidence -> B not redone, A not reserved;
        (3) A gets relevant evidence and passes re-review -> A starts exactly once."""
        q = queue_doc([
            ("Q-a", "wait", "ranked", wait_case(review_at="2026-12-23T09:00:00Z", owner="rsi-owner",
                                                trigger="upstream note", fallback="start A now")),
            ("Q-b", "now", "exploration", {}),
        ])
        m = mapping_doc(
            candidate_entry("cand_a", "Q-a", patch=str(self.patch_path), deferral=default_deferral()),
            candidate_entry("cand_b", "Q-b", patch=str(self.patch_path)),
        )
        self.configure_stub(queue_timing=q)
        timing = self.write_timing(q)
        mp = self.write_json("map.json", m)
        rounds = [
            self.round_entry("s1", hypothesis="h1", candidate_id="cand_a", number=1),
            self.round_entry("s2", hypothesis="h1", candidate_id="cand_b", number=2),
            self.round_entry("s3", hypothesis="h1", candidate_id="cand_a", number=3),
            self.round_entry("s4", hypothesis="h1", candidate_id="cand_a", number=4),
        ]
        config = self.write_rounds(rounds, path=self.dir / "demo-rounds.json")
        shared = ["--timing-policy", "on", "--timing", str(timing), "--timing-map", str(mp)]
        # Scheduling 1: A (ranked first) is deferred; B (exploration slot) starts.
        code, out, err = self.run_loop(config, "s1", *shared, "--now", NOW)
        self.assertEqual(code, 0, out + err)
        s1 = self.state("s1")
        self.assertEqual(s1["status"], "awaiting_owner")
        self.assertEqual(s1["candidate_id"], "cand_b")
        self.assertEqual(s1["selected_candidate"]["slot"], "exploration")
        self.assertEqual({x["candidate_id"]: x["reason"] for x in s1["skipped_candidates"]}["cand_a"], "wait")
        self.assertEqual(self.store()["calls"]["econ-s1"]["s1:candidate"]["candidate"], "cand_b")
        # Scheduling 2: same clock, no new evidence. Both A and B are deferred/started; nothing starts.
        code, out, err = self.run_loop(config, "s2", *shared, "--now", NOW)
        self.assertEqual(code, 0, out + err)
        s2 = self.state("s2")
        self.assertEqual(s2["status"], "scheduled_deferred_this_round")
        self.assertIsNone(s2["selected_candidate"])
        reasons = {x["candidate_id"]: x["reason"] for x in s2["timing_decision"]["skipped"]}
        self.assertEqual(reasons["cand_a"], "wait")
        self.assertEqual(reasons["cand_b"], "already_started")
        self.assertEqual(s2["scheduling"]["next_review"]["at"], "2026-12-23T09:00:00Z")
        # Neither B redone nor A reserved: no econ-s2 calls at all.
        self.assertEqual(self.store()["calls"].get("econ-s2", {}), {})
        self.assertEqual(self.reserves("s2"), [])
        # Scheduling 3: A gets relevant evidence and passes re-review -> A starts exactly once.
        events = self.write_json("events.json", {"events": [
            {"at": "2026-12-23T08:00:00Z", "event_id": "ev-1", "kind": "signal",
             "candidate_id": "cand_a", "signal_kind": "relevant_change", "detail": "upstream note arrived"},
            {"at": "2026-12-23T08:05:00Z", "event_id": "ev-2", "kind": "review",
             "candidate_id": "cand_a", "trigger_met": True, "observed": "upstream note seen",
             "changes": ["upstream note"], "rerun_experiment": False},
        ]})
        # At 2026-12-23T08:05:00Z the timing file's wait review_at is still in the future, so re-run
        # the timing decision with a case that now says "now" (evidence arrived): use a second
        # timing snapshot with the same id and a relevant signal, as the real `evolve queue`
        # would after the signal.
        timing2 = self.write_timing(q, name="timing2.json", as_of="2026-12-23T08:05:00Z")
        code, out, err = self.run_loop(config, "s3", "--timing-policy", "on", "--timing", str(timing2),
                                       "--timing-map", str(mp), "--events", str(events),
                                       "--now", "2026-12-23T08:05:00Z")
        self.assertEqual(code, 0, out + err)
        s3 = self.state("s3")
        self.assertEqual(s3["status"], "awaiting_owner")
        self.assertEqual(s3["candidate_id"], "cand_a")
        self.assertEqual(s3["selected_candidate"]["via"], "re_review")
        self.assertEqual(self.store()["calls"]["econ-s3"]["s3:candidate"]["candidate"], "cand_a")
        # A starts exactly once: a later scheduling cannot start A or B again.
        code, out, err = self.run_loop(config, "s4", "--timing-policy", "on", "--timing", str(timing2),
                                       "--timing-map", str(mp), "--events", str(events),
                                       "--now", "2026-12-23T08:05:00Z")
        self.assertEqual(code, 0, out + err)
        s4 = self.state("s4")
        self.assertEqual(s4["status"], "scheduled_no_eligible_candidate")
        self.assertEqual(
            {x["candidate_id"]: x["reason"] for x in s4["timing_decision"]["skipped"]},
            {"cand_a": "already_started", "cand_b": "already_started"})
        self.assertEqual(self.store()["calls"].get("econ-s4", {}), {})
        started = json.loads((self.state_dir / "started.json").read_text())["started"]
        self.assertEqual(sorted(started), ["cand_a", "cand_b"])


# --- real binary: the #86 timing output the policy consumes is the real read-only report --------


class RealBinaryTest(unittest.TestCase):
    def test_real_evolve_queue_timing_is_read_only_and_matches_policy_selection(self):
        if not os.path.isfile(BINARY) or not os.access(BINARY, os.X_OK):
            self.skipTest("harness binary not built at %s" % BINARY)
        tmp = Path(tempfile.mkdtemp(prefix="rsi015-real-"))
        try:
            home = tmp / "harness"
            (home / "engineers" / "default" / "tasks" / "T-20261222-a").mkdir(parents=True)
            (home / "engineers" / "default" / "journal").mkdir(parents=True)
            (home / "engineers" / "default" / "engineer.toml").write_text('[engineer]\nid = "rsi-015-test"\n')
            (home / "machine.toml").write_text('default = "default"\n')
            task = {"id": "T-20261222-a", "title": "rsi-015 task", "goal": "probe", "state": "active",
                    "created": "2026-12-22T09:00:00Z", "started": "2026-12-22T09:00:00Z",
                    "updated": "2026-12-22T09:00:00Z", "root": str(REPO), "base": "", "dod": [], "history": []}
            (home / "engineers" / "default" / "tasks" / "T-20261222-a" / "task.json").write_text(json.dumps(task))
            rows = []
            def add(ts, marks, session):
                rows.append({"ts": ts, "kind": "stop.block", "engineer": "rsi-015-test", "project": "harness",
                             "session": session, "task": "T-20261222-a", "open": marks, "why": "probe"})
            for idx, mark in enumerate(("claims:alpha", "claims:beta", "claims:gamma")):
                add("2026-12-22T09:0%d:00Z" % (idx + 1), [mark], "s1")
                add("2026-12-22T09:1%d:00Z" % (idx + 1), [mark], "s2" if idx < 2 else "s1")
            (home / "engineers" / "default" / "journal" / "2026-12.jsonl").write_text(
                "\n".join(json.dumps(r) for r in rows) + "\n")
            env = dict(os.environ)
            env.update({"HOME": str(tmp / "user"), "HARNESS_HOME": str(home),
                        "HARNESS_NOW": "2026-12-22T10:00:00Z"})
            (tmp / "user").mkdir()

            def run(*args):
                proc = subprocess.run([BINARY, *args], capture_output=True, text=True, env=env)
                return proc.returncode, proc.stdout, proc.stderr

            # A real evolution pair: 2 ranked slots with a 50% exploration slot holds the
            # low-repetition candidate in `exploration`.
            code, out, err = run("evolve", "queue", "--slots", "2", "--explore", "50")
            self.assertEqual(code, 0, out + err)
            code, out, err = run("evolve", "queue", "--json")
            self.assertEqual(code, 0, out + err)
            plain = json.loads(out)
            ranked_ids = [e["id"] for e in plain["ranked"]]
            exploration_ids = [e["id"] for e in plain["exploration"]]
            self.assertEqual(len(ranked_ids), 1, plain)
            self.assertEqual(len(exploration_ids), 1, plain)
            top = ranked_ids[0]
            explore = exploration_ids[0]
            self.assertNotIn(top, exploration_ids)

            top_case = {"id": top, "version": "v1", "evidence": ["journal:stall:claims:alpha"],
                        "reconsider_if": "the wall stops appearing", "authorization": "granted",
                        "signal": "none", "costs": {"human_minutes": {"save": 60, "delay": 5, "review": 5,
                                                                      "basis": "sample wait estimate"}},
                        "wait": {"owner": "rsi-owner", "trigger": "upstream note",
                                 "review_at": "2026-12-23T09:00:00Z", "fallback": "start now"}}
            explore_case = {"id": explore, "version": "v1", "evidence": ["journal:stall:claims:gamma"],
                            "reconsider_if": "the wall stops appearing", "authorization": "granted",
                            "signal": "none", "costs": {"human_minutes": {"save": 5, "delay": 20, "review": 5,
                                                                          "basis": "sample wait estimate"}}}
            timing = tmp / "timing.json"
            timing.write_text(json.dumps({"as_of": "2026-12-22T09:50:00Z",
                                          "cases": [top_case, explore_case]}))
            code, out, err = run("evolve", "queue", "--timing", str(timing), "--json")
            self.assertEqual(code, 0, out + err)
            qdoc = json.loads(out)
            self.assertIn("timing", qdoc)
            decisions = {row["id"]: row["decision"] for row in qdoc["timing"]["decisions"]}
            self.assertEqual(decisions[top], "wait", decisions)
            self.assertEqual(decisions[explore], "now", decisions)

            # The policy consumes the REAL binary timing output: top is deferred, exploration starts.
            m = mapping_doc(
                candidate_entry("cand_top", top, deferral=default_deferral()),
                candidate_entry("cand_explore", explore),
            )
            self.assertEqual(policy.validate_mapping(m), [])
            d = select(qdoc, m, now="2026-12-22T10:00:00Z")
            self.assertEqual(d["outcome"], "selected")
            self.assertEqual(d["selected"]["candidate_id"], "cand_explore")
            self.assertEqual(d["selected"]["slot"], "exploration")
            skipped = {s["candidate_id"]: s for s in d["skipped"]}
            self.assertEqual(skipped["cand_top"]["reason"], "wait")
            self.assertEqual(skipped["cand_top"]["next_review"]["owner"], "rsi-owner")
            self.assertEqual(skipped["cand_top"]["next_review"]["signal"], "upstream note")

            # Drop the exploration entry's case: the real binary still prints a decision for it,
            # because it synthesizes a default for a queue entry nobody decided about
            # (`rust/src/evolve/timing.rs`). The policy refuses that row by name; it never reads
            # it as a decision and never starts on it.
            partial = tmp / "timing-partial.json"
            partial.write_text(json.dumps({"as_of": "2026-12-22T09:50:00Z", "cases": [top_case]}))
            code, out, err = run("evolve", "queue", "--timing", str(partial), "--json")
            self.assertEqual(code, 0, out + err)
            qpartial = json.loads(out)
            synth = {row["id"]: row for row in qpartial["timing"]["decisions"]}
            self.assertIn(explore, synth, synth)
            self.assertEqual(synth[explore]["decision"], "owner_review", synth[explore])
            dp = select(qpartial, m, now="2026-12-22T10:00:00Z",
                        timing_cases=policy.explicit_case_ids(partial))
            self.assertIsNone(dp["selected"])
            row = next(r for r in dp["evaluated"] if r.get("candidate_id") == "cand_explore")
            self.assertEqual(row["reason"], "missing_timing_case")
            self.assertEqual(row["timing_case_source"], "synthesized_default")

            # A mapping may not borrow the other candidate's decision: cand_top's own case says
            # wait, so pointing its timing_case_id at the exploration entry's `now` must not start it.
            borrow = mapping_doc(candidate_entry("cand_top", top, deferral=default_deferral()))
            borrow["candidates"][0]["timing_case_id"] = explore
            self.assertTrue(any("timing_case_id" in g for g in policy.validate_mapping(borrow)))
            db = select(qdoc, borrow, now="2026-12-22T10:00:00Z", mapping_gaps=[])
            self.assertIsNone(db["selected"])
            self.assertEqual(
                next(r for r in db["evaluated"] if r.get("candidate_id") == "cand_top")["reason"],
                "borrowed_timing_case")

            # And the timing report is read-only: the store/queue files did not change.
            before = sorted(str(p.relative_to(home)) for p in home.rglob("*") if p.is_file())
            code, out, err = run("evolve", "queue", "--timing", str(timing), "--json")
            self.assertEqual(code, 0, out + err)
            after = sorted(str(p.relative_to(home)) for p in home.rglob("*") if p.is_file())
            self.assertEqual(before, after)
        finally:
            shutil.rmtree(tmp, ignore_errors=True)


class RealCaseTest(unittest.TestCase):
    """The real pending case under `cases/`: #22's next spend, put through the policy as it stands.

    Not a fixture of the policy: the facts come from the frozen RSI-002 round-1 report and the
    decision comes from the real binary's `evolve queue --timing` and the real ledger.
    """

    CASE = ROOT / "cases" / "rsi-002-round-2"
    LOOP_CASE = ROOT / "cases" / "rsi-005-three-rounds"

    def cases(self):
        return sorted(d for d in (ROOT / "cases").iterdir() if (d / "protocol.json").is_file())

    def test_every_case_mapping_and_its_timing_file_declare_the_same_one_real_case(self):
        directories = self.cases()
        # Both the spend #14 names (#22) and the one the brief misnamed (#20) are present.
        self.assertEqual([d.name for d in directories], ["rsi-002-round-2", "rsi-005-three-rounds"])
        for directory in directories:
            mapping = load(directory / "mapping.json")
            timing = load(directory / "timing.json")
            protocol = load(directory / "protocol.json")
            self.assertEqual(policy.validate_mapping(mapping), [], directory.name)
            self.assertEqual(protocol["kind"], "real", directory.name)
            self.assertIn(protocol["evidence_kind"], ("rsi002-rerun-parameters", "rsi005-real-proposal-arm"))
            self.assertEqual(len(mapping["candidates"]), 1, directory.name)
            candidate = mapping["candidates"][0]
            self.assertEqual(policy.explicit_case_ids(timing), {candidate["queue_id"]}, directory.name)
            self.assertEqual(candidate["timing_case_id"], candidate["queue_id"], directory.name)
            self.assertEqual(candidate["authorization"]["status"], "required", directory.name)
            # The owner gave a delivery date, so every case now carries the latest start issue #14's
            # rule computes from it — and still no wait plan, because 等 is not reachable here.
            module = self.case_module()
            commitment = module.commitment_view(protocol["commitment"], protocol["now"], timing["cases"][0])
            self.assertEqual(timing["cases"][0]["latest_start"], commitment["latest_start_at"], directory.name)
            self.assertTrue(commitment["timing_case_agrees"], directory.name)
            self.assertIsNone(timing["cases"][0].get("wait"), directory.name)
            # Every minute subtracted says whether it was measured or assumed, and where it came from.
            for name, part in commitment["subtracted_minutes"].items():
                self.assertIn(part["basis"], ("measured", "assumed"), (directory.name, name))
                self.assertTrue(part["source"].strip(), (directory.name, name))
            self.assertEqual(round(commitment["measured_minutes"] + commitment["assumed_minutes"], 3),
                             commitment["total_minutes"], directory.name)
            # The patch the candidate would apply is in the tree and touches only the declared path.
            patch = (REPO / candidate["plan"]["patch"]).read_text(encoding="utf-8")
            for path in candidate["plan"]["allowed_paths"]:
                self.assertIn(path, patch, directory.name)
        # Each case names the issue it is really about, and the mislabelled one says so.
        self.assertEqual(load(self.CASE / "protocol.json")["issue_short"], "#20")
        self.assertEqual(load(self.LOOP_CASE / "protocol.json")["issue_short"], "#22")
        self.assertIn("#22 是 RSI-005", (self.CASE / "README.md").read_text(encoding="utf-8"))
        patch = (REPO / load(self.CASE / "mapping.json")["candidates"][0]["plan"]["patch"]).read_text(encoding="utf-8")
        self.assertIn('"budget_usd": 2.5,', patch)
        self.assertIn('"runs": 3,', patch)

    def run_case(self, directory, tmp):
        proc = subprocess.run(
            [sys.executable, str(ROOT / "case.py"), "--case", str(directory),
             "--out", str(tmp / "out"), "--binary", BINARY],
            capture_output=True, text=True, cwd=str(REPO))
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("rsi015-case-ok", proc.stdout)
        return load(tmp / "out" / "decision.json"), proc.stdout

    def test_every_real_case_decides_pilot_and_reserves_nothing(self):
        if not os.path.isfile(BINARY) or not os.access(BINARY, os.X_OK):
            self.skipTest("harness binary not built at %s" % BINARY)
        for directory in self.cases():
            tmp = Path(tempfile.mkdtemp(prefix="rsi015-case-test-"))
            try:
                result, _ = self.run_case(directory, tmp)
                name = directory.name
                # The four-way answer comes from the product, not from the case file.
                self.assertEqual(result["timing_decision"]["decision"], "pilot", name)
                self.assertEqual(result["table_decision"]["zh"], "先试", name)
                self.assertEqual(result["timing_decision"]["authorization"], "required", name)
                # The latest start the binary read back is the one the #14 subtraction produced.
                self.assertEqual(result["timing_decision"]["latest_start"],
                                 result["commitment"]["latest_start_at"], name)
                # Nothing is reserved or dispatched, and two gates say so independently.
                self.assertEqual(result["policy_outcome"], "authorization_required", name)
                self.assertEqual(result["reserved_or_dispatched"], 0, name)
                self.assertTrue(result["decision"]["checks"]["budget"]["caps_absent"], name)
                self.assertEqual(result["decision"]["checks"]["budget"]["reconcile_error"], "", name)
                self.assertEqual(result["reconcile"]["calls"], [], name)
                self.assertIsNone(result["decision"]["selected"], name)
                # The live queue really is empty: the candidate is the standalone external:* study.
                self.assertEqual(result["live_queue"]["ranked"], [], name)
                row = result["decision"]["evaluated"][0]
                self.assertEqual(row["slot"], "external", name)
                self.assertEqual(row["reason"], "authorization_required", name)
                # The deadline is dated, not assumed: the latest start is the subtraction, it has
                # not passed at the case clock, and the same case reads 现在做 once it is reached.
                self.assertFalse(result["commitment"]["passed_at_now"], name)
                self.assertGreater(result["commitment"]["slack_minutes_at_now"], 0, name)
                self.assertFalse(result["commitment"]["business_hours_reading"]["passed_at_now"], name)
                self.assertEqual(result["at_latest_start_probe"]["decision"], "now", name)
                self.assertEqual(result["at_latest_start_probe"]["reason"], "latest start reached", name)
                # A delivery date alone does not reach 等, even in the shape most favourable to it.
                self.assertEqual(result["wait_probe"]["decision"], "owner_review", name)
                self.assertEqual(result["wait_probe"]["reason"], "unknown costs or conflicting units", name)
                # The deciding check still costs nothing, and the policy now has a shape for it
                # (issue #365): measured against the real ledger, not asserted. The owner's
                # authorization is what is still missing, and that is evidence, not a policy gap.
                limits = result["policy_limits"]
                self.assertEqual(limits["pilot_as_the_binary_reports_it"]["max_tokens"], 0, name)
                self.assertEqual(limits["pilot_as_the_binary_reports_it"]["max_cost_micro"], 0, name)
                for against in ("against_a_capped_round_of_the_same_shape",
                                "against_the_real_uncapped_round"):
                    self.assertTrue(limits[against]["ok"], name + ": " + against)
                    self.assertEqual(limits[against]["reason"], "zero_spend_pilot", name)
                self.assertIn("issue #365", limits["finding"], name)
                # The shipped decision is the one a fresh run produces.
                shipped = ROOT / "results" / "cases" / name / "decision.json"
                if shipped.is_file():
                    self.assertEqual(load(shipped), result, name)
            finally:
                shutil.rmtree(tmp, ignore_errors=True)

    def case_module(self):
        sys.path.insert(0, str(ROOT))
        import case as module  # noqa: E402

        return module

    def frozen_of(self, directory, module):
        protocol = load(directory / "protocol.json")
        return protocol, {path: module.load(REPO / path) for path in protocol["frozen"]}

    def test_the_rsi002_case_evidence_is_the_frozen_reports_own_arithmetic(self):
        module = self.case_module()
        protocol, frozen = self.frozen_of(self.CASE, module)
        evidence = module.rsi002_rerun_parameters(frozen, protocol)
        # Clause a: the degraded arm stopped on the budget, not the clock, so a timeout needs a
        # budget above the worst observed burn rate over the whole 600 s.
        clause_a = evidence["clause_a_timeout"]
        self.assertEqual([row["timed_out"] for row in clause_a["runs"]], [False, False])
        self.assertEqual(clause_a["budget_needed_for_timeout_usd"], 2.3802)
        self.assertEqual(clause_a["margin_at_proposed_budget"], 1.05)
        self.assertEqual(clause_a["verdict"], "reachable but under-specified")
        # Clause b: the band is a sample range, so more runs per arm cannot narrow it.
        clause_b = evidence["clause_b_noise_band"]
        self.assertEqual(clause_b["aa_band_usd"], {"min": 0.1263, "max": 1.3841, "width": 1.2578})
        self.assertEqual(clause_b["band_must_fall_below_usd"], 0.554)
        self.assertEqual(clause_b["required_shrink_ratio"], 0.4405)
        self.assertEqual(clause_b["verdict"], "unreachable by adding runs")
        # Cost: the raised budget makes the degraded arm spend more than the quote assumed.
        cost = evidence["cost"]
        self.assertEqual(cost["full_rerun_usd_by_runs_per_arm"], {"3": 8.84, "5": 14.73})
        self.assertEqual(cost["only_degraded_probe_usd"], 5.49)
        self.assertGreater(cost["full_rerun_usd_by_runs_per_arm"]["3"], protocol["quoted_cost_usd"][0])
        self.assertGreater(cost["full_rerun_usd_by_runs_per_arm"]["5"], protocol["quoted_cost_usd"][1])

    def test_the_rsi005_case_prices_both_halves_from_what_the_repo_already_measured(self):
        """#22's own next hypothesis is two halves with very different prices.

        The cheap half (a real proposal call) is priced with the product's own built-in table, the
        same one `economics reserve/settle` uses. The dear half (a real engineer in the comparison)
        is priced from the only real headless-engineer runs in this checkout, and is blocked first
        by the comparison plan's own caps, which were set for the fake engineer.
        """
        module = self.case_module()
        protocol, frozen = self.frozen_of(self.LOOP_CASE, module)
        evidence = module.rsi005_real_proposal_arm(frozen, protocol)

        # Round 1 bought no model call at all: that is why this decision exists.
        self.assertIn("real model spend 0", evidence["round_1_was_free"]["ledger_total_round_1"])
        self.assertEqual(evidence["round_1_was_free"]["proposal_usage_is_fixture_declared"],
                         {"input": 12000, "output": 2000, "cache_read": 0, "cache_write": 0})

        # Priced with rust/src/economics/ledger.rs DEFAULT_PRICING (builtin-2026-12-20).
        cheap = evidence["cheap_half_real_proposal_call"]
        self.assertEqual(cheap["by_model_usd"], {"haiku": 0.0528, "opus": 0.99, "sonnet": 0.198})
        self.assertEqual(cheap["at_round_model_usd"], 0.198)
        self.assertEqual(cheap["verdict"], "affordable now")

        # 3 rounds x 2 runs x 2 arms, priced from RSI-002's six measured real runs.
        dear = evidence["dear_half_real_engineer_runs"]
        self.assertEqual(dear["compare_runs"], 12)
        self.assertEqual(dear["measured_real_engineer"]["cost_usd"],
                         {"min": 0.1263, "mean": 0.8287, "max": 1.5584})
        self.assertEqual(dear["three_rounds_usd"], {"min": 1.52, "mean": 9.94, "max": 18.7})
        # The plan still carries the fake engineer's caps, and they bind first.
        self.assertEqual(dear["plan_caps_today"]["budget_usd"], 0.05)
        self.assertEqual(dear["plan_caps_today"]["timeout_s"], 60.0)
        self.assertTrue(dear["budget_cap_binds_below_every_measured_run"])
        self.assertEqual(dear["cheapest_measured_run_over_cap"], 2.5)
        self.assertEqual(dear["runs_the_timeout_would_cut_short"], 5)
        self.assertEqual(dear["verdict"], "blocked before it is a question of money")
        # The half the hypothesis names is a rounding error next to the half it does not.
        self.assertLess(evidence["split"]["proposal_share_of_mean_total"], 0.05)

    def test_a_delivery_date_makes_the_latest_start_computable_but_does_not_reach_wait(self):
        """The owner's delivery date closed one gap and not the other.

        #14's 等 needs an observable external change whose saving beats delay plus review, *and* a
        latest start. The delivery date supplies the latest start and prices delay. What waiting
        would save is still unknown, and `rust/src/evolve/timing.rs` reaches its `wait` branch only
        on `Balance::Wait`, while `balance()` returns `Uncertain` if any of save, delay or review is
        unknown. So a deadline dates the decision; it does not turn it into 等.
        """
        module = self.case_module()
        for directory in self.cases():
            protocol = load(directory / "protocol.json")
            timing = load(directory / "timing.json")
            commitment = module.commitment_view(protocol["commitment"], protocol["now"], timing["cases"][0])
            # The subtraction is delivery minus implementation, re-verification and rollback.
            self.assertEqual(commitment["delivery_at"], "2026-12-25T23:59:59Z", directory.name)
            self.assertEqual(sorted(commitment["subtracted_minutes"]),
                             ["implementation_minutes", "reverify_minutes", "rollback_minutes"])
            # Where the delivery date came from is recorded, because it cannot be checked here.
            self.assertIn("relayed", commitment["delivery_provenance"])
            # It has not passed, under either reading of "today".
            self.assertFalse(commitment["passed_at_now"], directory.name)
            self.assertFalse(commitment["business_hours_reading"]["passed_at_now"], directory.name)
            self.assertLess(commitment["business_hours_reading"]["latest_start_at"],
                            commitment["latest_start_at"], directory.name)
            # The case still declares no wait plan and the saving from waiting is still unknown.
            case = timing["cases"][0]
            self.assertIsNone(case.get("wait"), directory.name)
            self.assertIn("unknown", case["costs"]["cost_micro"]["save"], directory.name)
        # Known values on every dimension would be needed for a wait: that is what is missing.
        self.assertEqual(
            {"implementation_minutes", "reverify_minutes", "rollback_minutes"},
            set(load(self.LOOP_CASE / "protocol.json")["commitment"]) - {
                "delivery_at", "delivery_stated_as", "delivery_provenance"})

    def test_a_pilot_that_spends_nothing_is_a_legal_shape_and_reserves_nothing(self):
        """Issue #365, the gap both real cases found: the deciding check costs 0.

        `pilot` is the table's "先试", and in both cases the check that would settle it is an
        offline recomputation: 0 tokens, 0 micro-USD. `budget_check` used to require a positive
        `pilot.max_tokens`, so the cheapest decision-changing action in the table was refused as
        `pilot_invalid`. It is now a registered shape: both caps at 0 means the check spends
        nothing, and `budget_check` says so instead of refusing.

        Each assertion below, and what would make it fail:

        * the free pilot is allowed -- fails if `budget_check` refuses a pilot whose two caps are
          both 0, which is the refusal this issue is about;
        * it is allowed with the plan's real reserve unchanged -- fails if a free pilot forces the
          plan to claim the round costs nothing, which would be the second dishonest accounting
          the issue names (reserving against work that will not spend, or under-declaring it);
        * nothing is reserved -- fails if the detail stops saying so, which is the promise that
          makes a zero cap enforceable rather than implicit;
        * a half-zero cap is refused -- fails if `0 tokens / 500 micro-USD` is accepted, which
          would let a caller read a spending allowance out of a free check;
        * `plan.reserve_tokens: 0` is still an incomplete mapping -- fails if the plan gate was
          loosened along with the pilot gate. It was not, and it never blocked these cases: both
          declare a real reserve for the round the free check precedes (13,000,000 and 14,000,000
          tokens), so `pilot.max_tokens >= 1` was the only gate that fired. The issue names both.
        """
        free = {"question": "recompute the frozen report", "max_tokens": 0, "max_cost_micro": 0,
                "stop_if": "the parameters cannot produce the outcome"}
        ok, why, detail = policy.budget_check(reconcile_doc(), "sonnet", 13_000_000, pilot=free)
        self.assertTrue(ok, detail)
        self.assertEqual(why, "zero_spend_pilot")
        self.assertIn("nothing is reserved or dispatched", detail)
        # The plan's own reserve is reported, not demanded to be zero and not committed.
        self.assertIn("13000000 tokens stays uncommitted", detail)
        # It is allowed on the real uncapped round too: every gate below the pilot check is a gate
        # on spending, and a free check spends nothing. That is the shape both cases actually have.
        ok_uncapped, why_uncapped, _ = policy.budget_check(
            reconcile_doc(capped=False), "sonnet", 13_000_000, pilot=free)
        self.assertTrue(ok_uncapped)
        self.assertEqual(why_uncapped, "zero_spend_pilot")
        # Zero means the same on both axes: neither half-zero shape is a pilot.
        for half in (dict(free, max_cost_micro=500), dict(free, max_tokens=40000)):
            ok, why, detail = policy.budget_check(reconcile_doc(), "sonnet", 1, pilot=half)
            self.assertFalse(ok, half)
            self.assertEqual(why, "pilot_invalid", half)
            self.assertIn("caps both axes at zero", detail)
        # `max_tokens: false` is a malformed cap, not a free check: `False == 0` in Python.
        ok, why, detail = policy.budget_check(reconcile_doc(), "sonnet", 1,
                                              pilot=dict(free, max_tokens=False))
        self.assertFalse(ok)
        self.assertEqual(why, "pilot_invalid")
        self.assertIn("non-negative integer max_tokens", detail)
        # The plan gate is untouched: a plan that reserves nothing is still an incomplete mapping.
        mapping = load(self.CASE / "mapping.json")
        self.assertGreaterEqual(mapping["candidates"][0]["plan"]["reserve_tokens"], 1)
        mapping["candidates"][0]["plan"]["reserve_tokens"] = 0
        self.assertTrue(any("reserve_tokens" in gap for gap in policy.validate_mapping(mapping)))

    def test_the_records_that_called_this_a_policy_gap_say_it_was_closed(self):
        """Three records assert a gap that no longer exists; each must carry a dated amendment.

        `rust/tests/docs.rs` resolves links and heading anchors between the repository's own
        documents, but it cannot see an issue, and it skips any `https://` target -- so a pointer
        to issue #365 placed in a record is checked by nothing. What makes a forward pointer
        checked is a test asserting the pointer is there, not the pointer. This is that test.

        It fails if any of the three records drops its dated amendment, its pointer from the frozen
        passage to that amendment, or the correction that `plan.reserve_tokens >= 1` was never the
        gate here. Its subject is the shipped prose of these three files, read from disk; it says
        nothing about whether the prose is true, which is what the tests above are for.
        """
        records = {
            self.CASE / "README.md":
                "## 2026-12-25 补记 · 策略缺口已补：0 成本检查现在有合法形状（issue #365）",
            self.LOOP_CASE / "README.md":
                "## 2026-12-25 补记（六）· 策略缺口已补：0 成本检查现在有合法形状（issue #365）",
            ROOT / "README.md":
                "## 2026-12-25 补记 · 0 成本检查现在有合法形状（issue #365）",
        }
        for path, heading in records.items():
            text = path.read_text(encoding="utf-8")
            where = str(path.relative_to(REPO))

            def present(needle, why):
                # assertIn would print the whole README on failure; the path and the needle say it.
                self.assertTrue(needle in text, "%s: %s -- %r is missing" % (where, why, needle))

            # The amendment itself: dated, headed, and naming the issue that settled it.
            present(heading, "the dated amendment heading")
            present("https://github.com/Danceiny/harness/issues/365", "a link to the issue")
            # The new reason the policy returns, so the record names what replaced the refusal.
            present("zero_spend_pilot", "the reason that replaced pilot_invalid")
            # The frozen passage still says 策略缺口 and now points at the amendment from there:
            # the claim is dated, not edited away.
            gap_at = text.index("策略缺口")
            self.assertIn("已补", text[gap_at:gap_at + 400],
                          "%s: the frozen 策略缺口 passage does not point at the amendment" % where)
            # And the correction: only one of the two requirements the records named ever fired.
            present("plan.reserve_tokens >= 1", "the correction about which gate actually fired")

    def test_the_shipped_schema_declares_the_same_zero_cost_pilot_the_code_accepts(self):
        """`schema.json` is documentation of the rule `policy.py` enforces; they must agree.

        Nothing validates a mapping against the file (the repository keeps to the standard library
        and `validate_mapping` is hand-written), so the two can drift silently. This reads the
        shipped schema and fails if it still says a pilot cap must be positive while the code
        accepts 0, or if it stops requiring both caps to be zero together.
        """
        pilot = load(ROOT / "schema.json")["properties"]["candidates"]["items"]["properties"]["pilot"]
        self.assertEqual(pilot["properties"]["max_tokens"]["minimum"], 0)
        self.assertEqual(pilot["properties"]["max_cost_micro"]["minimum"], 0)
        shapes = {json.dumps(branch["properties"], sort_keys=True) for branch in pilot["oneOf"]}
        self.assertEqual(shapes, {
            json.dumps({"max_cost_micro": {"const": 0}, "max_tokens": {"const": 0}}, sort_keys=True),
            json.dumps({"max_cost_micro": {"minimum": 1}, "max_tokens": {"minimum": 1}}, sort_keys=True),
        })
        # The plan's reserve stays positive, and the schema says why.
        plan = load(ROOT / "schema.json")["properties"]["candidates"]["items"]["properties"]["plan"]
        self.assertEqual(plan["properties"]["reserve_tokens"]["minimum"], 1)

    def test_the_real_cases_own_zero_cost_pilot_is_now_accepted_on_a_capped_round(self):
        """The shape the real binary already emits, read from the cases, not planted here.

        `evolve queue --timing` accepts `max_tokens: 0` and reports the case as `pilot`
        (`rust/src/evolve/timing.rs` validates only the question and the stop condition), so the
        binary and the policy disagreed about the same object. This takes each case's pilot out of
        its own `timing.json` and checks the policy now agrees. It fails if a case stops declaring
        a free pilot, or if the policy refuses the one the product hands it.
        """
        for directory in self.cases():
            case = load(directory / "timing.json")["cases"][0]
            pilot = case["pilot"]
            self.assertEqual((pilot["max_tokens"], pilot["max_cost_micro"]), (0, 0), directory.name)
            reserve = load(directory / "mapping.json")["candidates"][0]["plan"]["reserve_tokens"]
            ok, why, detail = policy.budget_check(reconcile_doc(), "sonnet", reserve, pilot=pilot)
            self.assertTrue(ok, directory.name + ": " + detail)
            self.assertEqual(why, "zero_spend_pilot", directory.name)


def main():
    loader = unittest.TestLoader()
    suite = loader.loadTestsFromModule(sys.modules[__name__])
    runner = unittest.TextTestRunner(stream=sys.stdout, verbosity=2)
    result = runner.run(side_by_side(suite))
    total = result.testsRun
    failed = len(result.failures) + len(result.errors)
    print("rsi015 tests: %d/%d passed" % (total - failed, total))
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    sys.exit(main())
