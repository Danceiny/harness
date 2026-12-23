#!/usr/bin/env python3
"""RSI-015 (#90) tests: selection policy before any reservation, stop reasons, the registered pilot,
and the opt-in wiring in experiments/rsi-005/loop.py.

Run: python3 experiments/rsi-015/tests/test_selection.py
Prints `ok - test_<name>` lines and a final `rsi015 tests: N/N passed` summary.
Standard library Python only; no network, no model calls, never the real ~/.harness. The policy
and loop tests use the real harness binary (built by cargo or HARNESS_BIN) in a scratch home.
"""
from __future__ import annotations

import copy
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
EXPERIMENT = HERE.parent
REPO = EXPERIMENT.parent.parent
SAMPLES = EXPERIMENT / "samples"
LOOP = REPO / "experiments" / "rsi-005" / "loop.py"
STUB = REPO / "experiments" / "rsi-005" / "tests" / "stub_harness.py"

sys.path.insert(0, str(EXPERIMENT))
import schema_check  # noqa: E402
import selection as S  # noqa: E402

sys.path.insert(0, str(REPO / "experiments" / "rsi-014"))
import engine as deferral_engine  # noqa: E402


def harness_binary():
    return os.environ.get("HARNESS_BIN") or str(REPO / "target" / "debug" / "harness")


def read_json(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def write_json(path, value):
    Path(path).parent.mkdir(parents=True, exist_ok=True)
    Path(path).write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def snapshot_tree(root):
    rows = []
    for base, _dirs, files in os.walk(root):
        for name in files:
            path = os.path.join(base, name)
            rows.append((os.path.relpath(path, root), os.path.getsize(path)))
    return sorted(rows)


class PolicyBase(unittest.TestCase):
    """A scratch copy of samples/home for each test; the parent state comes from samples/state."""

    maxDiff = None

    def setUp(self):
        self.dir = Path(tempfile.mkdtemp(prefix="rsi015-test-"))
        self.home = self.dir / "harness"
        shutil.copytree(SAMPLES / "home", self.home)
        self.fakehome = self.dir / "fakehome"
        self.fakehome.mkdir()
        self.state_dir = self.dir / "state"
        self.state_dir.mkdir()
        shutil.copy(SAMPLES / "state" / "rsi-015-seed.json", self.state_dir / "rsi-015-seed.json")
        self.binary = harness_binary()
        if not os.path.isfile(self.binary):
            self.skipTest("harness binary not built; set HARNESS_BIN or build target/debug/harness")

    def tearDown(self):
        shutil.rmtree(self.dir, ignore_errors=True)

    def parent(self):
        return read_json(self.state_dir / "rsi-015-seed.json")

    def evaluate(self, *, mapping=None, timing=None, world=None, now="2026-12-23T00:00:00Z",
                 parent="default", budget_check=None, human_pause=None, state_dir="default",
                 pilot_ledger="none"):
        if parent == "default":
            parent_expectation = self.parent()
        elif parent == "missing":
            parent_expectation = None
        else:
            parent_expectation = parent
        if pilot_ledger == "none":
            pilot_ledger = str(self.dir / "pilot-ledger.json")
        return S.evaluate_policy(
            binary=self.binary, home=self.home, repo=REPO,
            mapping_path=Path(mapping) if mapping else (SAMPLES / "mapping.json"),
            timing_file=Path(timing) if timing else (SAMPLES / "timing-schedule1.json"),
            deferral_world_path=Path(world) if world else (SAMPLES / "world-schedule1.json"),
            now=now, parent_expectation=parent_expectation, budget_check=budget_check,
            human_pause=human_pause,
            state_dir=self.state_dir if state_dir == "default" else state_dir,
            pilot_ledger_path=pilot_ledger, fake_home=self.fakehome,
        )

    def temp_json(self, name, value):
        path = self.dir / name
        write_json(path, value)
        return path

    def write_round_state(self, round_id, status, **extra):
        doc = {"schema": "harness.rsi005.state/v1", "round_id": round_id, "status": status, **extra}
        write_json(self.state_dir / f"{round_id}.json", doc)
        return doc


class SchemaTest(unittest.TestCase):
    def test_schemas_are_versioned_json_schema_documents(self):
        expected = {
            "selection.schema.json": "harness.rsi015.selection/v1",
            "mapping.schema.json": "harness.rsi015.mapping/v1",
            "pilot-ledger.schema.json": "harness.rsi015.pilot-ledger/v1",
            "report.schema.json": "harness.rsi015.report/v1",
        }
        for name, schema_id in expected.items():
            doc = read_json(EXPERIMENT / "schema" / name)
            self.assertEqual(doc.get("$schema"), "https://json-schema.org/draft/2020-12/schema", name)
            self.assertEqual(doc.get("$id"), schema_id, name)
            self.assertIn("required", doc, name)
            self.assertEqual(doc["required"][0], "schema", name)

    def test_mapping_sample_matches_its_schema(self):
        schema = read_json(EXPERIMENT / "schema" / "mapping.schema.json")
        doc = read_json(SAMPLES / "mapping.json")
        self.assertEqual(schema_check.validate(doc, schema), [])
        # The validator catches a row that lacks the explicit round mapping.
        broken = copy.deepcopy(doc)
        del broken["candidates"][0]["round_id"]
        problems = schema_check.validate(broken, schema)
        self.assertTrue(any("round_id" in p for p in problems), problems)

    def test_deferral_world_samples_are_valid_rsi014_worlds(self):
        for name in ("world-schedule1.json", "world-schedule3.json", "world-pilot.json"):
            world = read_json(SAMPLES / name)
            self.assertEqual(world["schema"], "harness.rsi014.world/v1", name)
            state = deferral_engine.initial_state(world)
            for deferral_id, live in state["deferrals"].items():
                self.assertFalse(live.get("refused"), f"{name}/{deferral_id}: {live.get('gaps')}")

    def test_selection_decisions_validate_against_the_selection_schema(self):
        schema = read_json(EXPERIMENT / "schema" / "selection.schema.json")
        policy = PolicyBase("run")
        policy.setUp()
        try:
            selected = policy.evaluate()
            stopped = policy.evaluate(
                world=policy.temp_json("w.json", {**read_json(SAMPLES / "world-schedule1.json"), "events": []}))
            refused = policy.evaluate(mapping=policy.dir / "missing.json")
        finally:
            policy.tearDown()
        for doc in (selected, stopped, refused):
            self.assertEqual(schema_check.validate(doc, schema), [], doc.get("stop_reason"))
        self.assertFalse(selected["stopped"])
        self.assertEqual(stopped["stop_reason"], "deferred")
        self.assertEqual(refused["stop_reason"], "refused")


class PolicyDecisionTest(PolicyBase):
    def test_first_candidate_deferred_starts_the_next_mapped_candidate(self):
        doc = self.evaluate()
        self.assertFalse(doc["stopped"])
        self.assertIsNone(doc["stop_reason"])
        self.assertEqual(doc["selected"]["candidate_id"], "cand_rsi015_b")
        self.assertEqual(doc["selected"]["round_id"], "rsi-015-b")
        self.assertEqual(doc["selected"]["parent_relation"], "parent_suggestion_skipped")
        self.assertEqual(doc["parent"]["suggested_candidate_id"], "cand_rsi015_a")
        reasons = {s["queue_id"]: s["reason"] for s in doc["skipped"]}
        self.assertEqual(reasons["Q-508b3387"], "deferred")
        self.assertEqual(reasons["Q-d43636eb"], "deferred")
        self.assertIn("wait", doc["skipped"][0]["detail"])
        # The policy itself reserves nothing and waiting holds no worker/balance/opportunity.
        self.assertFalse(doc["reservation"]["made"])
        self.assertEqual(doc["waiting"], {"occupies_worker": False, "reserves_balance": False,
                                          "spends_experiment_opportunity": False})

    def test_exploration_slot_stays_in_the_running_and_can_be_selected(self):
        # With A deferred and B already completed, the exploration pick E (trigger met, timing now) starts.
        self.write_round_state("rsi-015-b", "awaiting_owner", result={"outcome": "accepted"})
        timing = read_json(SAMPLES / "timing-schedule1.json")
        for case in timing["cases"]:
            if case["id"] == "Q-d43636eb":
                case["costs"]["human_minutes"].update({"save": 1, "delay": 10, "review": 0})
                case.pop("wait", None)
        timing_path = self.temp_json("timing-explore.json", timing)
        world = read_json(SAMPLES / "world-schedule1.json")
        world["events"] = [{
            "at": "2026-12-22T12:00:00Z", "event_id": "ev-e-review", "kind": "review",
            "deferral_id": "D-rsi015-e", "trigger_met": True, "observed": "exploration signal arrived",
            "changes": ["signal:E"], "rerun_experiment": False,
        }]
        world_path = self.temp_json("world-explore.json", world)
        doc = self.evaluate(timing=timing_path, world=world_path)
        self.assertFalse(doc["stopped"], doc.get("detail"))
        self.assertEqual(doc["selected"]["candidate_id"], "cand_rsi015_e")
        self.assertEqual(doc["selected"]["queue_kind"], "exploration")
        self.assertTrue(doc["selected"]["exploration_slot_retained"])
        kinds = {c["candidate_id"]: c["queue_kind"] for c in doc["candidates"]}
        self.assertEqual(kinds["cand_rsi015_e"], "exploration")
        skipped = {s["queue_id"]: s["reason"] for s in doc["skipped"]}
        self.assertEqual(skipped["Q-9e2334f7"], "already_completed")

    def test_second_schedule_without_new_evidence_does_not_restart_or_reserve(self):
        # B finished in schedule 1; A is still deferred; no new event arrived.
        self.write_round_state("rsi-015-b", "awaiting_owner", result={"outcome": "accepted"})
        calls = []

        def forbidden_budget(row):
            calls.append(row)
            return {"ok": True, "kind": "ok", "detail": "unexpected"}

        doc = self.evaluate(budget_check=forbidden_budget, now="2026-12-23T12:00:00Z")
        self.assertTrue(doc["stopped"])
        self.assertEqual(doc["stop_reason"], "deferred")
        self.assertIsNone(doc["selected"])
        skipped = {s["queue_id"]: s["reason"] for s in doc["skipped"]}
        self.assertEqual(skipped["Q-508b3387"], "deferred")
        self.assertEqual(skipped["Q-9e2334f7"], "already_completed")
        self.assertEqual(skipped["Q-d43636eb"], "deferred")
        self.assertEqual(calls, [], "no reservation probe may run while nothing is eligible")
        self.assertEqual(doc["next_review_at"], "2026-12-24T00:00:00Z")
        self.assertIn("rsi-owner", doc["owners"])
        self.assertTrue(doc["signals"])
        self.assertFalse(doc["reservation"]["made"])
        self.assertEqual(doc["waiting"]["occupies_worker"], False)

    def test_all_deferred_reports_next_review_signal_owner_and_holds_nothing(self):
        world = read_json(SAMPLES / "world-schedule1.json")
        world["events"] = []
        for record in world["deferrals"]:
            if record["id"] == "D-rsi015-b":
                record["next_review_at"] = "2026-12-24T00:00:00Z"
        world_path = self.temp_json("world-deferred.json", world)
        doc = self.evaluate(world=world_path)
        self.assertTrue(doc["stopped"])
        self.assertEqual(doc["stop_reason"], "deferred")
        self.assertEqual(doc["at"], "2026-12-23T00:00:00Z")
        self.assertEqual(doc["next_review_at"], "2026-12-24T00:00:00Z")
        self.assertTrue(all(s for s in doc["signals"]))
        self.assertEqual(doc["owners"], ["rsi-owner"])
        self.assertFalse(doc["expired"])
        self.assertEqual(doc["reservation"]["made"], False)
        self.assertEqual(doc["waiting"], {"occupies_worker": False, "reserves_balance": False,
                                          "spends_experiment_opportunity": False})
        reasons = [s["reason"] for s in doc["skipped"]]
        self.assertEqual(reasons, ["deferred", "deferred", "deferred"])

    def test_all_deferred_expiry_hands_off_to_the_fallback_executor(self):
        world = read_json(SAMPLES / "world-schedule1.json")
        world["events"] = []
        world_path = self.temp_json("world-noevents.json", world)
        doc = self.evaluate(world=world_path, now="2026-12-31T00:00:00Z")
        self.assertEqual(doc["stop_reason"], "deferred")
        self.assertTrue(doc["expired"])
        self.assertEqual(sorted(doc["expired_candidates"]), ["cand_rsi015_a", "cand_rsi015_b", "cand_rsi015_e"])
        self.assertIsNone(doc["next_review_at"])
        self.assertEqual(doc["owners"], ["rsi-owner"])
        self.assertTrue(all(f["fallback"] and f["fallback_executor"] for f in doc["fallbacks"]))
        self.assertIn("fallback", doc["detail"])
        self.assertFalse(doc["reservation"]["made"])

    def test_manual_pause_is_its_own_stop_reason(self):
        doc = self.evaluate(human_pause={"paused": True, "source": "stop_file", "reason": "operator pause"})
        self.assertEqual(doc["stop_reason"], "manual_pause")
        self.assertIsNone(doc["selected"])
        self.assertEqual(doc["pause"]["reason"], "operator pause")
        self.assertTrue(all(s["reason"] == "manual_pause" for s in doc["skipped"]))
        self.assertFalse(doc["reservation"]["made"])

    def test_over_budget_is_its_own_stop_reason(self):
        round_def = {"id": "rsi-015-b", "budget": {"tokens": 10000, "cost_usd": 0.10},
                     "candidate": {"id": "cand_rsi015_b", "reserve_tokens": 15000}, "ledger_model": "sonnet"}
        check = S.round_budget_check(self.binary, self.home, REPO, round_def, "2026-12-23T00:00:00Z",
                                     fake_home=self.fakehome)
        doc = self.evaluate(budget_check=check)
        self.assertEqual(doc["stop_reason"], "budget")
        self.assertEqual(doc["budget_kind"], "over_budget")
        self.assertIsNone(doc["selected"])
        self.assertIn("tokens", doc["detail"])
        self.assertFalse(doc["reservation"]["made"])

    def test_no_absolute_cap_is_replay_only_and_dispatches_nothing(self):
        round_def = {"id": "rsi-015-b", "budget": {}, "candidate": {"id": "cand_rsi015_b", "reserve_tokens": 15000},
                     "ledger_model": "sonnet"}
        check = S.round_budget_check(self.binary, self.home, REPO, round_def, "2026-12-23T00:00:00Z",
                                     fake_home=self.fakehome)
        doc = self.evaluate(budget_check=check)
        self.assertEqual(doc["stop_reason"], "budget")
        self.assertEqual(doc["budget_kind"], "replay_only")
        self.assertIn("replay-only", doc["detail"])
        # The round exists uncapped (capped false) and nothing was reserved against it.
        econ = self.home / "engineers" / "default" / "rounds" / "econ-rsi-015-b"
        budget = read_json(econ / "budget.json")
        self.assertFalse(budget["capped"])
        calls = econ / "calls.jsonl"
        self.assertFalse(calls.exists() and calls.read_text().strip(), "replay-only must not write a reservation")

    def test_missing_mapping_refuses_with_the_queue_id_named(self):
        mapping = read_json(SAMPLES / "mapping.json")
        mapping["candidates"] = [c for c in mapping["candidates"] if c["candidate_id"] != "cand_rsi015_b"]
        doc = self.evaluate(mapping=self.temp_json("mapping-missing.json", mapping))
        self.assertEqual(doc["stop_reason"], "refused")
        self.assertIsNone(doc["selected"])
        self.assertIn("Q-9e2334f7", doc["refused_reason"])
        self.assertIn("missing mapping", doc["refused_reason"])
        self.assertFalse(doc["reservation"]["made"])

    def test_missing_explicit_timing_case_is_refused_not_defaulted(self):
        # The binary synthesizes a default advice for a queue entry the timing file does not name
        # (authorization unknown, version a digest); the policy must refuse, not accept that default.
        timing = read_json(SAMPLES / "timing-schedule1.json")
        timing["cases"] = [c for c in timing["cases"] if c["id"] != "Q-9e2334f7"]
        doc = self.evaluate(timing=self.temp_json("timing-missing.json", timing))
        self.assertEqual(doc["stop_reason"], "refused")
        self.assertIn("no explicit #86 timing case", doc["refused_reason"])
        self.assertIsNone(doc["selected"])

    def test_missing_deferral_record_is_refused(self):
        world = read_json(SAMPLES / "world-schedule1.json")
        world["deferrals"] = [d for d in world["deferrals"] if d["id"] != "D-rsi015-b"]
        world["events"] = [e for e in world["events"] if e.get("deferral_id") != "D-rsi015-b"]
        doc = self.evaluate(world=self.temp_json("world-missing.json", world))
        self.assertEqual(doc["stop_reason"], "refused")
        self.assertIn("D-rsi015-b", doc["refused_reason"])
        self.assertIsNone(doc["selected"])

    def test_missing_parent_state_refuses(self):
        doc = self.evaluate(parent="missing")
        self.assertEqual(doc["stop_reason"], "refused")
        self.assertIn("parent round state is missing", doc["refused_reason"])

    def test_unmappable_parent_suggestion_refuses(self):
        parent = read_json(self.state_dir / "rsi-015-seed.json")
        parent["next_hypothesis"] = "a hypothesis no mapped candidate carries"
        parent["next_round"] = "rsi-015-unknown"
        doc = self.evaluate(parent=parent)
        self.assertEqual(doc["stop_reason"], "refused")
        self.assertIn("parent suggestion cannot be mapped", doc["refused_reason"])

    def test_unknown_authorization_is_missing_evidence_and_refused(self):
        timing = read_json(SAMPLES / "timing-schedule1.json")
        for case in timing["cases"]:
            if case["id"] == "Q-9e2334f7":
                case.pop("authorization", None)
        doc = self.evaluate(timing=self.temp_json("timing-noauth.json", timing))
        self.assertEqual(doc["stop_reason"], "refused")
        self.assertIn("authorization", doc["refused_reason"])
        self.assertIsNone(doc["selected"])

    def test_authorization_required_is_skipped_not_dispatched(self):
        timing = read_json(SAMPLES / "timing-schedule1.json")
        for case in timing["cases"]:
            if case["id"] == "Q-9e2334f7":
                case["authorization"] = "required"
        doc = self.evaluate(timing=self.temp_json("timing-required.json", timing))
        self.assertIsNone(doc["selected"])
        self.assertNotEqual(doc["stop_reason"], "deferred")
        skipped = {s["queue_id"]: s["reason"] for s in doc["skipped"]}
        self.assertEqual(skipped["Q-9e2334f7"], "authorization_required")

    def test_repeated_evaluation_at_the_same_instant_is_identical(self):
        first = self.evaluate()
        second = self.evaluate()
        self.assertEqual(json.dumps(first, sort_keys=True), json.dumps(second, sort_keys=True))

    def test_reading_the_queue_and_probing_the_ledger_are_read_only(self):
        before = snapshot_tree(self.home)
        self.evaluate()
        after = snapshot_tree(self.home)
        self.assertEqual(before, after, "policy evaluation must not write to the harness home")


class PilotPolicyTest(PolicyBase):
    def pilot_mapping(self, **pilot_overrides):
        mapping = read_json(SAMPLES / "mapping.json")
        for row in mapping["pilots"]:
            if "pilot" in pilot_overrides and pilot_overrides["pilot"] is None:
                row.pop("pilot", None)
                continue
            row["pilot"].update(pilot_overrides)
        return mapping

    def test_pilot_only_selection_when_the_small_experiment_is_registered(self):
        doc = self.evaluate(timing=SAMPLES / "timing-pilot.json", world=SAMPLES / "world-pilot.json")
        self.assertFalse(doc["stopped"], doc.get("detail"))
        self.assertEqual(doc["selected"]["candidate_id"], "cand_rsi015_pilot")
        self.assertEqual(doc["selected"]["kind"], "pilot")
        self.assertEqual(doc["selected"]["queue_kind"], "external")
        self.assertEqual(doc["selected"]["pilot"]["max_tokens"], 1200)
        skipped = {s["queue_id"]: s["reason"] for s in doc["skipped"]}
        self.assertEqual(skipped["Q-9e2334f7"], "pilot_only")
        self.assertEqual(skipped["Q-508b3387"], "deferred")

    def test_unregistered_pilot_is_refused_before_any_reservation(self):
        mapping = self.pilot_mapping(pilot=None)
        doc = self.evaluate(mapping=self.temp_json("mapping-nopilot.json", mapping),
                            timing=SAMPLES / "timing-pilot.json", world=SAMPLES / "world-pilot.json")
        self.assertEqual(doc["stop_reason"], "refused")
        self.assertIn("pilot", doc["refused_reason"])
        self.assertIsNone(doc["selected"])

    def test_pilot_gate_stops_at_an_answer_or_a_limit(self):
        mapping = self.temp_json("mapping-gate.json", self.pilot_mapping())
        ledger = self.dir / "gate-ledger.json"
        gate = S.pilot_gate(mapping, "cand_rsi015_pilot", ledger)
        self.assertTrue(gate["allowed"])
        self.assertEqual(gate["limits"]["remaining_tokens"], 1200)
        S.record_pilot(ledger, candidate_id="cand_rsi015_pilot", outcome="failed", tokens=500,
                       cost_micro=2700, event_id="attempt-1")
        gate = S.pilot_gate(mapping, "cand_rsi015_pilot", ledger)
        self.assertTrue(gate["allowed"])
        self.assertEqual(gate["limits"]["remaining_tokens"], 700)
        S.record_pilot(ledger, candidate_id="cand_rsi015_pilot", outcome="answer", tokens=500,
                       cost_micro=3300, event_id="attempt-2", answer="yes")
        gate = S.pilot_gate(mapping, "cand_rsi015_pilot", ledger)
        self.assertFalse(gate["allowed"])
        self.assertIn("answer", gate["reason"])
        # A duplicate event id never adds a second attempt.
        again = S.record_pilot(ledger, candidate_id="cand_rsi015_pilot", outcome="answer", tokens=500,
                               cost_micro=3300, event_id="attempt-2", answer="yes")
        self.assertTrue(again["duplicate"])
        self.assertEqual(len(read_json(ledger)["attempts"]), 2)

    def test_pilot_gate_stops_at_the_attempt_and_token_limits(self):
        mapping = self.temp_json("mapping-gate2.json", self.pilot_mapping(max_attempts=1))
        ledger = self.dir / "gate-ledger2.json"
        S.record_pilot(ledger, candidate_id="cand_rsi015_pilot", outcome="failed", tokens=500,
                       cost_micro=2700, event_id="attempt-1")
        gate = S.pilot_gate(mapping, "cand_rsi015_pilot", ledger)
        self.assertFalse(gate["allowed"])
        self.assertIn("attempt limit", gate["reason"])
        mapping3 = self.temp_json("mapping-gate3.json", self.pilot_mapping(max_attempts=5))
        ledger3 = self.dir / "gate-ledger3.json"
        S.record_pilot(ledger3, candidate_id="cand_rsi015_pilot", outcome="failed", tokens=1200,
                       cost_micro=6000, event_id="attempt-1")
        gate = S.pilot_gate(mapping3, "cand_rsi015_pilot", ledger3)
        self.assertFalse(gate["allowed"])
        self.assertIn("limit reached", gate["reason"])

    def test_pilot_without_a_declared_attempt_is_refused(self):
        attempt, problem = S.pilot_attempt(SAMPLES / "mapping.json", "cand_rsi015_pilot", 3)
        self.assertIsNone(attempt)
        self.assertIn("declares no outcome for attempt 3", problem)


class PilotLoopTest(PolicyBase):
    """The pilot round through loop.py on the real binary: bounded attempts, settle each, stop at answer."""

    def rounds_config(self, mapping=None):
        config = read_json(SAMPLES / "rounds.json")
        config["timing_policy"]["mapping"] = str(mapping or (SAMPLES / "mapping.json"))
        return self.temp_json("rounds-pilot.json", config)

    def run_loop(self, config, round_id, *extra, state_dir=None, work=None, target=None):
        env = os.environ.copy()
        env["HARNESS_HOME"] = str(self.home)
        env.pop("HARNESS_NOW", None)
        proc = subprocess.run(
            [sys.executable, str(LOOP), "run", "--round", round_id, "--config", str(config),
             "--state-dir", str(state_dir or self.state_dir), "--scratch", str(work or (self.dir / "work")),
             "--home", str(self.fakehome), "--repo", str(REPO), "--harness", self.binary,
             "--harness-home", str(self.home), "--target-dir", str(target or (self.dir / "target")),
             "--now", "2026-12-23T00:00:00Z",
             "--timing", str(SAMPLES / "timing-pilot.json"),
             "--world", str(SAMPLES / "world-pilot.json"), *extra],
            env=env, text=True, capture_output=True, timeout=180,
        )
        return proc.returncode, proc.stdout, proc.stderr

    def pilot_state(self):
        return read_json(self.state_dir / "rsi-015-pilot.json")

    def test_pilot_resumes_after_a_reserve_crash_and_stops_at_the_answer(self):
        config = self.rounds_config()
        code, out, err = self.run_loop(config, "rsi-015-pilot", "--crash-after-reserve")
        self.assertEqual(code, 75, out + err)
        state = self.pilot_state()
        self.assertEqual(state["resume_from"], "pilot")
        self.assertEqual({k: v["status"] for k, v in state["steps"].items()},
                         {"plan": "done", "select": "done", "pilot": "reserved"})
        self.assertNotIn("pilot-ledger.json", os.listdir(self.state_dir))

        # Resume: the held reservation is reused, attempt 1 is settled once and reports no answer.
        code, out, err = self.run_loop(config, "rsi-015-pilot")
        self.assertEqual(code, 2, out + err)
        state = self.pilot_state()
        self.assertEqual(state["status"], "pilot_retry_ready")
        self.assertEqual(state["resume_from"], "pilot")
        ledger = read_json(self.state_dir / "pilot-ledger.json")
        self.assertEqual(len(ledger["attempts"]), 1)
        first = ledger["attempts"][0]
        self.assertEqual(first["event_id"], "rsi-015-pilot:pilot:1")
        self.assertEqual(first["outcome"], "failed")
        self.assertEqual(first["cost_micro"], 2700)  # 400 input × 3 + 100 output × 15 micro-USD

        # Trigger again: attempt 2 is the answer; the pilot completes and the task is closed.
        code, out, err = self.run_loop(config, "rsi-015-pilot")
        self.assertEqual(code, 0, out + err)
        state = self.pilot_state()
        self.assertEqual(state["status"], "pilot_complete")
        self.assertIsNone(state["resume_from"])
        result = state["result"]
        self.assertEqual(result["outcome"], "answer")
        self.assertEqual(result["attempt"], 2)
        self.assertIn("D1", result["answer"])
        self.assertEqual(result["task_close"]["done_exit"], 0)
        ledger = read_json(self.state_dir / "pilot-ledger.json")
        self.assertEqual([a["event_id"] for a in ledger["attempts"]],
                         ["rsi-015-pilot:pilot:1", "rsi-015-pilot:pilot:2"])
        self.assertEqual([a["cost_micro"] for a in ledger["attempts"]], [2700, 3300])
        ledger_schema = read_json(EXPERIMENT / "schema" / "pilot-ledger.schema.json")
        self.assertEqual(schema_check.validate(ledger, ledger_schema), [])
        self.assertEqual(state["cost"]["tokens"], 1000)
        self.assertEqual(state["cost"]["cost_micro"], 6000)
        self.assertEqual(state["cost"]["cost_usd"], 0.006)
        self.assertNotEqual(result["reservation"]["status"], "reserved_again")
        self.assertEqual(result["reservation"]["status"], "reserved")
        # Two calls reserved, two settled, one settle event each.
        econ = read_json(self.home / "engineers" / "default" / "rounds" / "econ-rsi-015-pilot" / "budget.json")
        self.assertTrue(econ["capped"])
        # A duplicate trigger of the completed pilot is a no-op.
        before = snapshot_tree(self.home)
        code, out, err = self.run_loop(config, "rsi-015-pilot")
        self.assertEqual(code, 0, out + err)
        self.assertIn("duplicate trigger ignored", out)
        self.assertEqual(self.pilot_state()["cost"], state["cost"])
        self.assertEqual(snapshot_tree(self.home), before)

    def test_pilot_stops_at_the_limit_without_an_answer(self):
        mapping = read_json(SAMPLES / "mapping.json")
        mapping["pilots"][0]["pilot"]["simulated_attempts"][1]["outcome"] = "failed"
        mapping_path = self.temp_json("mapping-limit.json", mapping)
        config = self.rounds_config(mapping_path)
        code, out, err = self.run_loop(config, "rsi-015-pilot")
        self.assertEqual(code, 2, out + err)
        self.assertEqual(self.pilot_state()["status"], "pilot_retry_ready")
        code, out, err = self.run_loop(config, "rsi-015-pilot")
        self.assertEqual(code, 0, out + err)
        state = self.pilot_state()
        self.assertEqual(state["status"], "pilot_complete")
        self.assertEqual(state["result"]["outcome"], "limit_reached")
        self.assertFalse(state["result"]["gate_after"]["allowed"])
        self.assertEqual(state["result"]["attempt"], 2)
        self.assertEqual(state["cost"]["cost_micro"], 6000)
        # A third trigger must not run a third attempt: the round is terminal.
        code, out, err = self.run_loop(config, "rsi-015-pilot")
        self.assertEqual(code, 0, out + err)
        self.assertIn("duplicate trigger ignored", out)

    def test_pilot_round_refuses_an_undeclared_attempt_before_reserving(self):
        mapping = read_json(SAMPLES / "mapping.json")
        mapping["pilots"][0]["pilot"]["simulated_attempts"] = mapping["pilots"][0]["pilot"]["simulated_attempts"][:1]
        mapping["pilots"][0]["pilot"]["max_attempts"] = 2
        mapping_path = self.temp_json("mapping-noattempt.json", mapping)
        config = self.rounds_config(mapping_path)
        code, out, err = self.run_loop(config, "rsi-015-pilot")
        self.assertEqual(code, 2, out + err)
        self.assertEqual(self.pilot_state()["status"], "pilot_retry_ready")
        code, out, err = self.run_loop(config, "rsi-015-pilot")
        self.assertEqual(code, 2, out + err)
        state = self.pilot_state()
        # Attempt 2 has no declared outcome: the step is refused before any reservation.
        self.assertEqual(state["status"], "stopped_refused")
        self.assertIn("missing pilot declaration", (state.get("stopped") or {}).get("reason", ""))
        calls = self.home / "engineers" / "default" / "rounds" / "econ-rsi-015-pilot" / "calls.jsonl"
        if calls.exists():
            ids = [json.loads(line).get("call_id") for line in calls.read_text().splitlines() if line.strip()]
            self.assertNotIn("rsi-015-pilot:pilot:2", ids)


class LoopPolicyTest(PolicyBase):
    """Stop-at-select outcomes through loop.py on the real binary: nothing is created or reserved."""

    def run_loop(self, config, round_id, *extra, state_dir=None, now="2026-12-23T00:00:00Z"):
        env = os.environ.copy()
        env["HARNESS_HOME"] = str(self.home)
        env.pop("HARNESS_NOW", None)
        proc = subprocess.run(
            [sys.executable, str(LOOP), "run", "--round", round_id, "--config", str(config),
             "--state-dir", str(state_dir or self.state_dir), "--scratch", str(self.dir / "work"),
             "--home", str(self.fakehome), "--repo", str(REPO), "--harness", self.binary,
             "--harness-home", str(self.home), "--target-dir", str(self.dir / "target"),
             "--now", now, *extra],
            env=env, text=True, capture_output=True, timeout=180,
        )
        return proc.returncode, proc.stdout, proc.stderr

    def rounds_config(self, **policy_overrides):
        config = read_json(SAMPLES / "rounds.json")
        config["timing_policy"].update(policy_overrides)
        return self.temp_json("rounds-test.json", config)

    def test_deferred_round_holds_no_worker_no_balance_and_spends_no_opportunity(self):
        config = self.rounds_config()
        code, out, err = self.run_loop(config, "rsi-015-a")
        self.assertEqual(code, 2, out + err)
        state = read_json(self.state_dir / "rsi-015-a.json")
        self.assertEqual(state["status"], "stopped_deferred")
        self.assertEqual(state["resume_from"], "select")
        self.assertIsNone(state.get("task_id"), "a waiting round must not create a task (worker)")
        self.assertEqual({k: v["status"] for k, v in state["steps"].items()},
                         {"plan": "done", "select": "stopped"})
        self.assertEqual(state["cost"]["cost_micro"], 0)
        stopped = state["stopped"]
        self.assertEqual(stopped["next_review_at"], "2026-12-24T00:00:00Z")
        self.assertIn("rsi-owner", stopped["owners"])
        self.assertTrue(stopped["signals"])
        self.assertEqual(stopped["selected_candidate"], "cand_rsi015_b")
        self.assertEqual(stopped["selection"]["selected"]["candidate_id"], "cand_rsi015_b")
        # No economics round and no reservation for A; the scratch repo was never checked out.
        rounds_dir = self.home / "engineers" / "default" / "rounds"
        self.assertFalse((rounds_dir / "econ-rsi-015-a").exists(),
                         "a waiting round must not create an economics round")
        self.assertFalse((self.dir / "work" / "repo").exists())
        # A repeated trigger re-evaluates the policy; still nothing is created or reserved.
        code, out, err = self.run_loop(config, "rsi-015-a")
        self.assertEqual(code, 2, out + err)
        state2 = read_json(self.state_dir / "rsi-015-a.json")
        self.assertEqual(state2["status"], "stopped_deferred")
        self.assertEqual(len(state2["selection_stops"]), 2)
        self.assertEqual(len(state2["stop_history"]), 1)
        self.assertIsNone(state2.get("task_id"))
        self.assertFalse((rounds_dir / "econ-rsi-015-a").exists())

    def test_refused_round_reports_the_reason_and_creates_nothing(self):
        config = self.rounds_config(mapping=str(self.dir / "no-such-mapping.json"))
        code, out, err = self.run_loop(config, "rsi-015-a")
        self.assertEqual(code, 2, out + err)
        state = read_json(self.state_dir / "rsi-015-a.json")
        self.assertEqual(state["status"], "stopped_refused")
        self.assertIn("mapping", state["stopped"]["refused_reason"])
        self.assertIsNone(state.get("task_id"))
        self.assertEqual(state["cost"]["cost_micro"], 0)
        self.assertFalse((self.home / "engineers" / "default" / "rounds").exists())

    def test_budget_stop_is_distinct_from_deferred(self):
        config = read_json(SAMPLES / "rounds.json")
        for entry in config["rounds"]:
            if entry["id"] == "rsi-015-b":
                entry["budget"] = {"tokens": 20000, "cost_usd": 0.10}
        config_path = self.temp_json("rounds-tight.json", config)
        code, out, err = self.run_loop(config_path, "rsi-015-b")
        self.assertEqual(code, 2, out + err)
        state = read_json(self.state_dir / "rsi-015-b.json")
        self.assertEqual(state["status"], "stopped_budget")
        self.assertEqual(state["stopped"]["budget_kind"], "over_budget")
        self.assertIsNone(state.get("task_id"))
        self.assertIn("tokens", state["stopped"]["detail"])
        self.assertEqual(state["cost"]["cost_micro"], 0)

    def test_manual_pause_stops_everything_and_resumes_to_re_evaluate(self):
        config = self.rounds_config()
        pause_file = self.state_dir / "PAUSE"
        pause_file.write_text("operator pause for review\n")
        code, out, err = self.run_loop(config, "rsi-015-a")
        self.assertEqual(code, 2, out + err)
        state = read_json(self.state_dir / "rsi-015-a.json")
        self.assertEqual(state["status"], "stopped_human_pause")
        self.assertEqual(state["stopped"]["pause"]["reason"], "operator pause for review")
        self.assertIsNone(state.get("task_id"))
        # While paused another trigger changes nothing.
        before = snapshot_tree(self.home)
        code, out, err = self.run_loop(config, "rsi-015-a")
        self.assertEqual(code, 2, out + err)
        self.assertIn("still paused", out)
        self.assertEqual(snapshot_tree(self.home), before)
        # Removing the pause resumes: the policy runs and reports A deferred (not selected).
        pause_file.unlink()
        code, out, err = self.run_loop(config, "rsi-015-a")
        self.assertEqual(code, 2, out + err)
        state = read_json(self.state_dir / "rsi-015-a.json")
        self.assertEqual(state["status"], "stopped_deferred")
        self.assertTrue(state.get("selection"))
        self.assertFalse((self.home / "engineers" / "default" / "rounds").exists())

    def test_all_deferred_expiry_reports_the_fallback_through_the_loop(self):
        world = read_json(SAMPLES / "world-schedule1.json")
        world["events"] = []
        world_path = self.temp_json("world-noevents.json", world)
        config = self.rounds_config(deferral_world=str(world_path))
        code, out, err = self.run_loop(config, "rsi-015-a", now="2026-12-31T00:00:00Z")
        self.assertEqual(code, 2, out + err)
        state = read_json(self.state_dir / "rsi-015-a.json")
        self.assertEqual(state["status"], "stopped_deferred")
        stopped = state["stopped"]
        self.assertTrue(stopped["expired"])
        self.assertIn("cand_rsi015_a", stopped["expired_candidates"])
        self.assertIn("cand_rsi015_b", stopped["expired_candidates"])
        self.assertIn("rsi-owner", stopped["owners"])
        fallback = next(f for f in stopped["fallbacks"] if f["candidate_id"] == "cand_rsi015_a")
        self.assertEqual(fallback["fallback"], "Start the full experiment for candidate A now.")
        self.assertEqual(fallback["fallback_executor"], "rsi-owner")
        self.assertIsNone(stopped["next_review_at"])
        self.assertIsNone(state.get("task_id"))


def make_fixture_repo(root):
    """The small two-file repository the rsi-005 tests use to exercise an unchanged #22 round."""
    (root / "rust" / "src").mkdir(parents=True)
    (root / "rust" / "src" / "brief.rs").write_text("pub fn budget() -> usize {\n    1500\n}\n")
    (root / "docs").mkdir(parents=True)
    (root / "docs" / "configuration.md").write_text("# brief\nmax_chars = 1500\n")
    (root / ".gitignore").write_text("target/\n")
    git = lambda *args: subprocess.run(
        ["git", "-C", str(root), "-c", "user.name=rsi-015-test",
         "-c", "user.email=rsi-015-test@example.invalid", *args],
        text=True, capture_output=True, check=True).stdout.strip()
    subprocess.run(["git", "init", "-q", str(root)], check=True)
    git("symbolic-ref", "HEAD", "refs/heads/main")
    git("add", "-A")
    git("commit", "-q", "-m", "fixture base")
    return git("rev-parse", "HEAD")


class SwitchOffTest(unittest.TestCase):
    """With the switch absent or false the original #22 path runs untouched (stub harness)."""

    maxDiff = None

    def setUp(self):
        self.dir = Path(tempfile.mkdtemp(prefix="rsi015-off-"))
        self.harness_home = self.dir / "harness"
        self.harness_home.mkdir(parents=True)
        self.state_dir = self.dir / "state"
        self.scratch = self.dir / "scratch"
        self.home = self.dir / "home"
        self.home.mkdir()
        self.target = self.dir / "target"
        self.stub_log = self.dir / "stub-calls.jsonl"
        self.repo = self.dir / "fixture-repo"
        self.base_sha = make_fixture_repo(self.repo)
        self.patch = self.dir / "fixture.patch"
        self.patch.write_text(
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

    def tearDown(self):
        shutil.rmtree(self.dir, ignore_errors=True)

    def write_rounds(self, extra_config):
        config = {
            "schema": "harness.rsi005.rounds/v1",
            "base_sha": self.base_sha,
            "holdout_spec": "experiments/rsi-011/holdout/holdout.json",
            "rsi_dir": "rsi",
            "ledger_model": "sonnet",
            "rounds": [{
                "id": "r1", "number": 1, "title": "test round 1", "parent_experiment": "rsi-011",
                "selected_from": "test", "hypothesis": "h1",
                "candidate": {
                    "key": "cand_a", "id": "cand_a", "patch": str(self.patch),
                    "allowed_paths": ["rust/src/brief.rs", "rust/src/config.rs", "docs/configuration.md"],
                    "hypothesis": "h1", "prep": "auto", "reserve_tokens": 15000,
                    "proposal_usage": {"input": 12000, "output": 2000, "cache_read": 0, "cache_write": 0},
                },
                "budget": {"tokens": 60000, "cost_usd": 0.60},
                "compare": {"runs": 2, "reserve_tokens": 15000,
                            "expectation": {"item": "task_done", "direction": "up"}},
                "next_hypothesis": {"accepted": "n1", "rejected": "n1"},
            }],
        }
        config.update(extra_config)
        path = self.dir / "rounds.json"
        path.write_text(json.dumps(config, indent=2))
        return path

    def run_loop(self, config):
        env = os.environ.copy()
        env["HARNESS_HOME"] = str(self.harness_home)
        env["RSI005_STUB_ARMS"] = "1"
        env["RSI005_STUB_LOG"] = str(self.stub_log)
        env.pop("HARNESS_NOW", None)
        proc = subprocess.run(
            [sys.executable, str(LOOP), "run", "--round", "r1", "--config", str(config),
             "--state-dir", str(self.state_dir), "--scratch", str(self.scratch), "--home", str(self.home),
             "--repo", str(self.repo), "--harness", str(STUB), "--target-dir", str(self.target)],
            env=env, text=True, capture_output=True, timeout=120,
        )
        return proc.returncode, proc.stdout, proc.stderr

    def stub_argv(self):
        return [json.loads(line)["argv"] for line in self.stub_log.read_text().splitlines() if line.strip()]

    def check_original_round(self, config):
        code, out, err = self.run_loop(config)
        self.assertEqual(code, 0, out + err)
        state = read_json(self.state_dir / "r1.json")
        self.assertEqual(state["status"], "awaiting_owner")
        self.assertIsNone(state["resume_from"])
        self.assertEqual({k: v["status"] for k, v in state["steps"].items()},
                         {s: "done" for s in ["plan", "select", "candidate", "compare", "reverify", "decide", "next"]})
        self.assertEqual(state["cost"]["tokens"], 27200)
        self.assertEqual(state["cost"]["cost_micro"], 120000)
        self.assertTrue(state["task_id"])
        self.assertEqual(state["steps"]["plan"]["result"]["task_id"], state["task_id"])
        self.assertEqual(state["steps"]["plan"]["result"]["economics_round_created"], True)
        # Adoption stays with the original flow: not adopted, not merged, owner decision required.
        result = state["result"]
        self.assertEqual(result["outcome"], "accepted")
        self.assertFalse(result["adopted"])
        self.assertFalse(result["merged"])
        self.assertTrue(result["requires_owner_authorization"])
        self.assertEqual(result["adopt_exit_code"], 2)
        self.assertTrue(result["owner_decision_ask"])
        # The timing policy was never consulted: no --timing call and no policy selection recorded.
        self.assertNotIn("selection", state)
        for argv in self.stub_argv():
            self.assertNotIn("--timing", argv, argv)
        return state

    def test_switch_absent_runs_the_original_22_path(self):
        self.check_original_round(self.write_rounds({}))

    def test_switch_false_runs_the_original_22_path_even_with_broken_policy_paths(self):
        state = self.check_original_round(self.write_rounds({
            "timing_policy": {
                "enabled": False,
                "mapping": str(self.dir / "missing-mapping.json"),
                "timing_file": str(self.dir / "missing-timing.json"),
                "deferral_world": str(self.dir / "missing-world.json"),
            },
        }))
        self.assertNotIn("selection", state)


if __name__ == "__main__":
    loader = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])

    def flatten(suite):
        for item in suite:
            if isinstance(item, unittest.TestSuite):
                yield from flatten(item)
            else:
                yield item

    total = 0
    failed = 0
    for case in flatten(loader):
        result = unittest.TestResult()
        case.run(result)
        total += 1
        if result.wasSuccessful():
            print(f"ok - {case.id().split('.')[-1]}")
        else:
            failed += 1
            for _, trace in result.failures + result.errors:
                print(f"not ok - {case.id().split('.')[-1]}\n{trace}")
    print(f"rsi015 tests: {total - failed}/{total} passed")
    sys.exit(0 if failed == 0 else 1)
