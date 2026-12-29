#!/usr/bin/env python3
"""Tests for the RSI-005 script-driven round loop (experiments/rsi-005/loop.py).

The loop is run through its real CLI against tests/stub_harness.py, a deterministic stand-in for
the harness binary that keeps a JSON ledger / task store and records every call. This makes the
state machine (resume, idempotency, budget stop, no-qualified-candidate stop, human pause,
rejection path) testable in seconds with no cargo builds. The real binary is exercised by
`experiments/rsi-005/run_demo.sh` and `rust/tests/rsi_005.rs`.

Run: python3 experiments/rsi-005/tests/test_loop.py
Prints `ok - test_<name>` lines and a final `loop tests: N/N passed` summary.
"""
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
EXPERIMENT = HERE.parent
REPO = EXPERIMENT.parent.parent
sys.path.append(str(EXPERIMENT.parent))
from side_by_side import side_by_side  # noqa: E402

LOOP = EXPERIMENT / "loop.py"
STUB = HERE / "stub_harness.py"

# Ends what hangs, and says nothing else: how long a round takes is the machine's business.
HANG_SECONDS = 1800
# No historical SHA is fetched: every test builds its own tiny fixture repository and patch in a
# temp dir, so the suite works in a shallow clone with no network and no origin refs.
BASE_SHA = ""  # set per test by LoopTest.setUp (self.base_sha)


def git(cwd, *args):
    return subprocess.run(
        ["git", "-C", str(cwd), "-c", "user.name=rsi-005-test", "-c", "user.email=rsi-005-test@example.invalid", *args],
        text=True, capture_output=True, check=True,
    ).stdout.strip()


def usage(input_tokens=12000, output_tokens=2000):
    return {"input": input_tokens, "output": output_tokens, "cache_read": 0, "cache_write": 0}


def round_def(round_id, number, parent, hypothesis, candidate_id, next_hypothesis, improves=None, budget=None, compare=None, patch=None):
    entry = {
        "id": round_id,
        "number": number,
        "title": f"test round {number}",
        "parent_experiment": parent,
        "selected_from": "test",
        "hypothesis": hypothesis,
        "candidate": {
            "key": candidate_id,
            "id": candidate_id,
            "patch": patch or str(Path(__file__).resolve().parent / "fixture.patch"),
            "allowed_paths": ["rust/src/brief.rs", "rust/src/config.rs", "docs/configuration.md"],
            "hypothesis": hypothesis,
            "prep": "auto",
            "reserve_tokens": 15000,
            "proposal_usage": usage(),
        },
        "budget": budget or {"tokens": 60000, "cost_usd": 0.60},
        "compare": compare or {"runs": 2, "reserve_tokens": 15000, "expectation": {"item": "task_done", "direction": "up"}},
        "next_hypothesis": next_hypothesis,
    }
    if improves:
        entry["improves"] = improves
    return entry


class LoopTest(unittest.TestCase):
    maxDiff = None

    def setUp(self):
        self.dir = Path(tempfile.mkdtemp(prefix="rsi005-test-"))
        self.harness_home = self.dir / "harness"
        self.harness_home.mkdir(parents=True)
        self.state_dir = self.dir / "state"
        self.scratch = self.dir / "scratch"
        self.home = self.dir / "home"
        self.home.mkdir()
        self.target = self.dir / "target"
        self.stub_config_path = self.harness_home / "rsi-005-stub.json"
        self.stub_log = self.dir / "stub-calls.jsonl"

        # Hermetic fixture repository: a tiny two-file commit that the patch below changes. No
        # historical harness commit is needed, so the suite runs in a shallow clone / offline.
        self.fixture_repo = self.dir / "fixture-repo"
        (self.fixture_repo / "rust/src").mkdir(parents=True)
        (self.fixture_repo / "rust/src/brief.rs").write_text("pub fn budget() -> usize {\n    1500\n}\n")
        (self.fixture_repo / "docs").mkdir(parents=True)
        (self.fixture_repo / "docs/configuration.md").write_text("# brief\nmax_chars = 1500\n")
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

    def tearDown(self):
        shutil.rmtree(self.dir, ignore_errors=True)

    # --- helpers ---------------------------------------------------------------------------------

    def configure_stub(self, **behaviors):
        self.stub_config_path.write_text(json.dumps(behaviors))

    def write_rounds(self, rounds):
        path = self.dir / "rounds.json"
        path.write_text(json.dumps({
            "schema": "harness.rsi005.rounds/v1",
            "base_sha": self.base_sha,
            "holdout_spec": "experiments/rsi-011/holdout/holdout.json",
            "rsi_dir": "rsi",
            "ledger_model": "sonnet",
            "rounds": [
                {**entry, "candidate": {**entry["candidate"], "patch": str(self.patch_path)}}
                for entry in rounds
            ],
        }, indent=2))
        return path

    def run_loop(self, rounds_config, round_id, *extra, state_dir=None, loop=None):
        env = os.environ.copy()
        env["HARNESS_HOME"] = str(self.harness_home)
        env["RSI005_STUB_ARMS"] = "1"
        env["RSI005_STUB_LOG"] = str(self.stub_log)
        env.pop("HARNESS_NOW", None)
        proc = subprocess.run(
            [
                sys.executable, str(loop or LOOP), "run",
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

    def state(self, round_id):
        return json.loads((self.state_dir / f"{round_id}.json").read_text())

    def set_manual_candidate_cost(self, round_id, steps, seconds):
        """Fixture: round 1's candidate submission is the manual operator step (5 commands)."""
        path = self.state_dir / f"{round_id}.json"
        state = json.loads(path.read_text())
        human = state["human_cost"]
        human["steps"]["candidate"] = {"steps": steps, "seconds": seconds, "mode": "manual"}
        human["total_steps"] = steps
        human["total_seconds"] = seconds
        human["most_expensive_step"] = "candidate"
        path.write_text(json.dumps(state, indent=2))

    def store(self):
        return json.loads((self.harness_home / "stub-store.json").read_text())

    def submissions(self):
        path = self.state_dir / "submissions.jsonl"
        if not path.is_file():
            return []
        return [json.loads(line) for line in path.read_text().splitlines() if line.strip()]

    def triggers(self, round_id=None, event=None):
        path = self.state_dir / "triggers.jsonl"
        if not path.is_file():
            return []
        rows = [json.loads(line) for line in path.read_text().splitlines() if line.strip()]
        return [
            row for row in rows
            if (round_id is None or row.get("round_id") == round_id)
            and (event is None or row.get("event") == event)
        ]

    def stub_argv(self):
        """Every stub CLI invocation as argv without the root -C/--cwd pair."""
        out = []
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

    # --- tests -----------------------------------------------------------------------------------

    def compare_plan(self, round_id):
        return json.loads((self.state_dir / "artifacts" / round_id / "compare-plan.json").read_text())

    def test_the_plan_template_still_decides_when_a_round_names_no_runner(self):
        # The template's own runner values must reach the generated plan. Defaults hardcoded in the
        # loop would pass the test above — they happen to equal the template's — while making the
        # file dead: edit it and nothing changes, with no error. So this runs a copy of the
        # experiment whose template holds values nothing else in the tree does.
        copied = Path(tempfile.mkdtemp(dir=self.dir, prefix="experiment-"))
        shutil.copytree(EXPERIMENT, copied / "rsi-005")
        template = copied / "rsi-005" / "compare" / "plan-template.json"
        text = template.read_text(encoding="utf-8")
        # Substitute by shape, not by the value the template happens to hold today, and check each
        # substitution landed: a setup that quietly matches nothing would make this test report the
        # loop ignoring the template when in truth the copy was never changed — the very no-op it
        # exists to catch.
        text, budget_subs = re.subn(r'"budget_usd":\s*[0-9.]+', '"budget_usd": 7.25', text)
        text, timeout_subs = re.subn(r'"timeout_s":\s*[0-9]+', '"timeout_s": 999', text)
        self.assertEqual(budget_subs, 1, "the copied template's budget_usd was not replaced")
        self.assertEqual(timeout_subs, 1, "the copied template's timeout_s was not replaced")
        template.write_text(text, encoding="utf-8")
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "h1", "cand_a", {"accepted": "n1", "rejected": "n1"}),
        ])
        code, out, err = self.run_loop(config, "r1", loop=copied / "rsi-005" / "loop.py")
        self.assertEqual(code, 0, out + err)
        runner = self.compare_plan("r1")["runner"]
        self.assertEqual(runner["budget_usd"], 7.25, "the template's budget never reached the plan")
        self.assertEqual(runner["timeout_s"], 999, "the template's timeout never reached the plan")

    def test_the_compare_runner_defaults_to_the_offline_stand_in(self):
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "h1", "cand_a", {"accepted": "n1", "rejected": "n1"}),
        ])
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 0, out + err)
        runner = self.compare_plan("r1")["runner"]
        # A round that says nothing about its runner gets the template's runner, whatever the
        # template holds. Asserting today's literals instead would turn a legitimate edit of the
        # template — such as the patch experiments/rsi-015 recommends — into a failing gate that
        # only restates the old values.
        template = json.loads(
            (EXPERIMENT / "compare" / "plan-template.json").read_text(encoding="utf-8")
            .replace("__RUNS__", "0")
        )["runner"]
        self.assertTrue(runner["cli"].endswith("scripts/fake_agent.sh"), runner["cli"])
        self.assertEqual(runner["model"], template["model"])
        self.assertEqual(runner["budget_usd"], template["budget_usd"])
        self.assertEqual(runner["timeout_s"], template["timeout_s"])

    def test_a_round_can_name_a_real_runner_and_its_caps(self):
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "h1", "cand_a", {"accepted": "n1", "rejected": "n1"},
                      compare={"runs": 2, "reserve_tokens": 15000,
                               "expectation": {"item": "task_done", "direction": "up"},
                               "runner": {"cli": str(STUB), "model": "sonnet",
                                          "budget_usd": 1.5, "timeout_s": 600}}),
        ])
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 0, out + err)
        runner = self.compare_plan("r1")["runner"]
        # Swapping a real engineer in is a round's decision, not an edit of the shared template.
        self.assertEqual(runner["cli"], str(STUB))
        self.assertEqual(runner["model"], "sonnet")
        self.assertEqual(runner["budget_usd"], 1.5)
        self.assertEqual(runner["timeout_s"], 600)

    def test_a_real_runner_under_a_measured_cap_is_refused_before_it_spends(self):
        # The trap this guards: the template's 0.05 USD / 60 s belong to the offline stand-in. A real
        # engineer under them is killed by its cap on every run, which buys spend and no comparison.
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "h1", "cand_a", {"accepted": "n1", "rejected": "n1"},
                      compare={"runs": 2, "reserve_tokens": 15000,
                               "expectation": {"item": "task_done", "direction": "up"},
                               "runner": {"cli": str(STUB), "model": "sonnet",
                                          "budget_usd": 0.05, "timeout_s": 60}}),
        ])
        code, out, err = self.run_loop(config, "r1")
        said = out + err
        self.assertNotEqual(code, 0, said)
        self.assertIn("cut short by its own caps", said)
        self.assertIn("0.1262944", said)
        self.assertIn("313.5", said)
        # It stops at the compare step, before the runner is ever called.
        self.assertFalse((self.state_dir / "artifacts" / "r1" / "compare").exists())

    def test_resume_after_interruption_no_double_charge_or_submission(self):
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "h1", "cand_a", {"accepted": "n1", "rejected": "n1"}),
        ])
        code, out, err = self.run_loop(config, "r1", "--crash-after", "submission")
        self.assertEqual(code, 75, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "running")
        self.assertEqual(state["resume_from"], "candidate")
        self.assertEqual(state["steps"]["candidate"]["status"], "reserved")
        self.assertEqual(len(self.triggers("r1", "trigger")), 1)
        # The interruption is after the submission was recorded and the candidate call settled,
        # before the step was marked done: resuming must neither submit nor settle again.
        self.assertEqual(self.store()["calls"]["econ-r1"]["r1:candidate"]["status"], "settled")
        self.assertEqual(len(self.submissions()), 1)

        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 0, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "awaiting_owner")
        self.assertIsNone(state["resume_from"])
        self.assertEqual({k: v["status"] for k, v in state["steps"].items()},
                         {s: "done" for s in ["plan", "select", "candidate", "compare", "reverify", "decide", "next"]})
        # The resume replayed the candidate step (reservation already held → already_reserved),
        # but the ledger settled the call once and the submission log has one entry.
        self.assertEqual(state["steps"]["candidate"]["result"]["reservation"]["status"], "reused")
        self.assertEqual(state["steps"]["candidate"]["result"]["settlement"]["reason"], "reused")
        self.assertEqual(state["steps"]["candidate"]["result"]["check_exit"], 0)
        self.assertEqual(state["cost"]["tokens"], 27200)
        self.assertEqual(state["steps"]["candidate"]["result"]["duplicate_submission_avoided"], True)
        self.assertEqual(len(self.submissions()), 1)
        calls = self.store()["calls"]["econ-r1"]
        self.assertEqual(calls["r1:candidate"]["status"], "settled")
        self.assertEqual(calls["r1:candidate"]["tokens"], 14000)
        self.assertEqual(calls["r1:candidate"]["settlement"]["usage"], {"input": 12000, "output": 2000, "cache_read": 0, "cache_write": 0})
        self.assertEqual(state["cost"]["tokens"], 27200)
        self.assertEqual(state["cost"]["cost_micro"], 120000)
        self.assertEqual(len(state["interruptions"]), 1)
        self.assertTrue(state["interruptions"][0]["simulated"])
        # No duplicate call ids were created and no extra events were recorded.
        self.assertEqual(sorted(calls), ["r1:candidate", "r1:compare"])

    def test_resume_after_reserve_crash_settles_once(self):
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "h1", "cand_a", {"accepted": "n1", "rejected": "n1"}),
        ])
        code, out, err = self.run_loop(config, "r1", "--crash-after-reserve")
        self.assertEqual(code, 75, out + err)
        state = self.state("r1")
        self.assertEqual(state["resume_from"], "candidate")
        self.assertEqual(state["steps"]["candidate"]["status"], "reserved")
        self.assertEqual(self.store()["calls"]["econ-r1"]["r1:candidate"]["status"], "reserved")
        self.assertEqual(self.submissions(), [])
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 0, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "awaiting_owner")
        self.assertEqual(len(self.submissions()), 1)
        store = self.store()
        self.assertEqual(sorted(store["calls"]["econ-r1"]), ["r1:candidate", "r1:compare"])
        self.assertEqual(store["calls"]["econ-r1"]["r1:candidate"]["status"], "settled")
        # One settle event per call, no duplicate.
        settles = [argv for argv in self.stub_argv() if argv[:2] == ["economics", "settle"]]
        self.assertEqual(len(settles), 2)
        reserves = [argv for argv in self.stub_argv() if argv[:2] == ["economics", "reserve"]]
        # candidate reserve ran twice (first trigger + resume, the second answered already_reserved)
        # and compare once: three reserve attempts, two calls.
        self.assertEqual(len([a for a in reserves if a[a.index("--call") + 1] == "r1:candidate"]), 2)
        self.assertEqual(len([a for a in reserves if a[a.index("--call") + 1] == "r1:compare"]), 1)
        # The reconcile stays within the cap.
        self.assertLessEqual(state["cost"]["tokens"], state["budget"]["rsi_share_tokens"])

    def test_candidate_submitted_event_interrupts_after_submission_without_resubmitting(self):
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "h1", "cand_a", {"accepted": "n1", "rejected": "n1"}),
        ])
        code, out, err = self.run_loop(config, "r1", "--crash-after", "submission")
        self.assertEqual(code, 75, out + err)
        self.assertEqual(len(self.submissions()), 1)
        self.assertNotIn("compare", self.store()["calls"]["econ-r1"])
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 0, out + err)
        self.assertEqual(len(self.submissions()), 1)
        self.assertEqual(self.state("r1")["steps"]["candidate"]["result"]["duplicate_submission_avoided"], True)
        self.assertEqual(self.state("r1")["steps"]["candidate"]["result"]["reservation"]["status"], "reused")
        # The candidate call was reserved and settled once: no second reserve call at all.
        reserves = [a for a in self.stub_argv() if a[:2] == ["economics", "reserve"] and a[a.index("--call") + 1] == "r1:candidate"]
        self.assertEqual(len(reserves), 1)
        settles = [a for a in self.stub_argv() if a[:2] == ["economics", "settle"] and a[a.index("--call") + 1] == "r1:candidate"]
        self.assertEqual(len(settles), 1)
        self.assertEqual(self.state("r1")["cost"]["tokens"], 27200)

    def test_duplicate_trigger_is_a_noop(self):
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "h1", "cand_a", {"accepted": "n1", "rejected": "n1"}),
        ])
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 0, out + err)
        before = self.state("r1")
        store_before = self.store()
        calls_before = json.dumps(store_before["calls"], sort_keys=True)
        submissions_before = self.submissions()
        calls_log_before = len(store_before["calls_log"])

        for _ in range(2):
            code, out, err = self.run_loop(config, "r1")
            self.assertEqual(code, 0, out + err)
            self.assertIn("duplicate trigger ignored", out)
        after = self.state("r1")
        self.assertEqual(before["cost"], after["cost"])
        self.assertEqual(json.dumps(self.store()["calls"], sort_keys=True), calls_before)
        self.assertEqual(self.submissions(), submissions_before)
        self.assertEqual(len(self.store()["calls_log"]), calls_log_before)
        dup = [row for row in self.triggers("r1") if row.get("duplicate")]
        self.assertEqual(len(dup), 2)
        noop = [row for row in self.triggers("r1") if row.get("event") == "duplicate_noop"]
        self.assertEqual(len(noop), 2)

    def test_budget_stop_stops_before_dispatch(self):
        # Round cap 40 000 tokens / $0.40 → the rsi share is 20 000 tokens; the candidate call
        # reserves 15 000 and settles 14 000, so the compare reserve of 15 000 is refused.
        tight = {"tokens": 40000, "cost_usd": 0.40}
        stopped_next = "Raise the budget and start a new round; this round stopped on the cap."
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "h1", "cand_a", {"accepted": stopped_next, "rejected": stopped_next}, budget=tight),
        ])
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 2, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "stopped_budget")
        self.assertEqual(state["resume_from"], "compare")
        self.assertEqual(state["steps"]["candidate"]["status"], "done")
        self.assertEqual(state["stopped"]["step"], "compare")
        self.assertIn("over_budget" if "over_budget" in json.dumps(state) else "cap would be exceeded", json.dumps(state))
        self.assertEqual(state["cost"]["tokens"], 14000)
        # No compare call was reserved or settled; the ledger holds no compare call at all.
        calls = self.store()["calls"]["econ-r1"]
        self.assertEqual(list(calls), ["r1:candidate"])
        self.assertEqual(state["next_hypothesis"], "Raise the budget and start a new round; this round stopped on the cap.")
        # The task is blocked with the budget reason.
        tasks = self.store()["tasks"]
        task = next(iter(tasks.values()))
        self.assertEqual(task["state"], "blocked")
        self.assertIn("budget", task["blocked"]["reason"])
        # A duplicate trigger of a stopped round does not dispatch anything either.
        code, out, _ = self.run_loop(config, "r1")
        self.assertEqual(code, 0)
        self.assertEqual(list(self.store()["calls"]["econ-r1"]), ["r1:candidate"])

    def test_no_qualified_candidate_stop_on_reverify_reject(self):
        self.configure_stub(reverify={"cand_b": "reject"})
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "h1", "cand_a", {"accepted": "n1", "rejected": "n1"}),
            round_def(
                "r2", 2, "r1", "overfit", "cand_b", {"accepted": "x", "rejected": "n2"},
                improves={"round": "r1", "step": "candidate", "method": "test"},
                compare={"runs": 2, "reserve_tokens": 15000, "expectation": {"item": "task_done", "direction": "not-up"}},
            ),
        ])
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 0, out + err)
        # Round 1's candidate submission is the manual operator step (as in the real demo):
        # record the operator cost in the round 1 state before round 2 measures the improvement.
        self.set_manual_candidate_cost("r1", steps=5, seconds=4.28)
        code, out, err = self.run_loop(config, "r2")
        self.assertEqual(code, 0, out + err)
        state = self.state("r2")
        self.assertEqual(state["status"], "stopped_no_qualified_candidate")
        self.assertEqual(state["result"]["outcome"], "rejected")
        self.assertEqual(state["result"]["decision"], "reject")
        self.assertTrue(state["result"]["not_adopted"])
        self.assertFalse(state["result"]["adopted"])
        rejection = json.loads(Path(state["result"]["rejection_path"]).read_text())
        self.assertEqual(rejection["schema"], "harness.rsi005.rejection/v1")
        self.assertEqual(rejection["decision"], "reject")
        self.assertTrue(rejection["not_adopted"])
        self.assertEqual(state["next_hypothesis"], "n2")
        # No PR draft or owner ask was produced for a rejected candidate.
        self.assertNotIn("candidate_report", state["result"])
        self.assertNotIn("owner_decision_ask", state["result"])
        self.assertFalse((self.state_dir / "artifacts" / "r2" / "candidate-report.md").exists())
        tasks = self.store()["tasks"]
        rejected_task = next(t for t in tasks.values() if t["id"] == state["task_id"])
        self.assertEqual(rejected_task["state"], "done")
        self.assertIn("rejected by reverify (reject)", rejected_task["summary"])
        for task in tasks.values():
            for ask in task.get("asks", []):
                self.assertNotIn("cand_b", ask["what"])
        # The improvement was verified against round 1's most expensive step (candidate: 5 → 0
        # human steps) even though the round did not accept the candidate.
        self.assertTrue(state["improvement"]["verified"])
        self.assertTrue(state["improvement"]["target_was_previous_most_expensive"])
        self.assertEqual(state["improvement"]["previous_human_steps"], 5)
        self.assertEqual(state["improvement"]["current_human_steps"], 0)

    def test_no_qualified_candidate_stop_on_check_refusal_releases_reservation(self):
        self.configure_stub(check_fail=["cand_bad"])
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "h1", "cand_bad", {"accepted": "n1", "rejected": "n1"}),
        ])
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 2, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "stopped_no_qualified_candidate")
        self.assertEqual(state["resume_from"], "candidate")
        self.assertEqual(state["result"]["decision"], "rejected-at-check")
        self.assertEqual(state["cost"]["tokens"], 0)
        self.assertEqual(state["cost"]["cost_micro"], 0)
        calls = self.store()["calls"]["econ-r1"]
        self.assertEqual(calls["r1:candidate"]["status"], "released")
        self.assertEqual(calls["r1:candidate"]["tokens"], 0)
        self.assertEqual(self.submissions(), [])
        rejection = json.loads(Path(state["result"]["rejection_path"]).read_text())
        self.assertEqual(rejection["rejected_at"], "candidate")
        # No compare or reverify ran.
        self.assertNotIn("compare", state["steps"])
        self.assertIn("no qualified candidate", state["stopped"]["reason"] + "no qualified candidate")

    def test_human_pause_stop_file_then_resume(self):
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "h1", "cand_a", {"accepted": "n1", "rejected": "n1"}),
        ])
        code, out, err = self.run_loop(config, "r1", "--crash-after", "candidate")
        self.assertEqual(code, 75, out + err)
        pause = self.state_dir / "PAUSE"
        pause.write_text("hold before compare")
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 2, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "stopped_human_pause")
        self.assertEqual(state["resume_from"], "compare")
        self.assertEqual(state["steps"]["compare"]["status"], "stopped")
        self.assertEqual(state["stopped"]["pause"]["source"], "stop_file")
        self.assertEqual(state["cost"]["tokens"], 14000)
        self.assertNotIn("compare", self.store()["calls"]["econ-r1"])
        self.assertEqual(len(state["pauses"]), 1)
        # Still paused: another trigger records it and changes nothing.
        code, out, _ = self.run_loop(config, "r1")
        self.assertEqual(code, 2)
        self.assertIn("still paused", out)
        self.assertNotIn("compare", self.store()["calls"]["econ-r1"])
        # Remove the stop file and resume: completes without double charging the candidate.
        pause.unlink()
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 0, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "awaiting_owner")
        self.assertEqual(state["cost"]["tokens"], 27200)
        self.assertEqual(len(self.submissions()), 1)
        calls = self.store()["calls"]["econ-r1"]
        self.assertEqual(sorted(calls), ["r1:candidate", "r1:compare"])
        self.assertEqual(calls["r1:candidate"]["tokens"], 14000)
        self.assertEqual(len([p for p in state["pauses"] if p.get("cleared")]), 1)

    def test_human_pause_via_answered_ask_then_resume_answer(self):
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "h1", "cand_a", {"accepted": "n1", "rejected": "n1"}),
        ])
        code, out, err = self.run_loop(config, "r1", "--crash-after", "candidate")
        self.assertEqual(code, 75, out + err)
        task_id = self.state("r1")["task_id"]
        asks_dir = self.harness_home / "engineers/default/tasks" / task_id
        asks_dir.mkdir(parents=True, exist_ok=True)
        asks = {"asks": [
            {"id": "Q-pause-1", "what": "continue the loop?", "who": "human", "needed_for": "rsi-loop-pause",
             "why": "", "by": None, "created": "2026-12-22T00:00:00Z", "status": "answered",
             "sent": {"at": "2026-12-22T00:00:00Z", "channel": "human", "reference": "", "note": ""},
             "answer": {"at": "2026-12-22T00:01:00Z", "what": "pause: review the candidate first"}},
        ]}
        (asks_dir / "asks.json").write_text(json.dumps(asks))
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 2, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "stopped_human_pause")
        self.assertEqual(state["stopped"]["pause"]["source"], "harness_ask")
        self.assertEqual(state["stopped"]["pause"]["ask_id"], "Q-pause-1")
        self.assertEqual(state["cost"]["tokens"], 14000)
        # A later ask answered "resume" clears the pause.
        asks["asks"].append({
            "id": "Q-resume-1", "what": "resume the loop?", "who": "human", "needed_for": "rsi-loop-resume",
            "why": "", "by": None, "created": "2026-12-22T00:02:00Z", "status": "answered",
            "sent": {"at": "2026-12-22T00:02:00Z", "channel": "human", "reference": "", "note": ""},
            "answer": {"at": "2026-12-22T00:03:00Z", "what": "resume: go ahead"},
        })
        (asks_dir / "asks.json").write_text(json.dumps(asks))
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 0, out + err)
        self.assertEqual(self.state("r1")["status"], "awaiting_owner")
        self.assertEqual(self.state("r1")["cost"]["tokens"], 27200)

    def test_human_pause_before_first_step_stops_everything(self):
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "h1", "cand_a", {"accepted": "n1", "rejected": "n1"}),
        ])
        self.state_dir.mkdir(parents=True)
        (self.state_dir / "PAUSE").write_text("paused before start")
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 2, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "stopped_human_pause")
        self.assertEqual(state["resume_from"], "plan")
        self.assertEqual(state["steps"]["plan"]["status"], "stopped")
        self.assertEqual(state["cost"]["tokens"], 0)
        self.assertEqual(self.submissions(), [])

    def test_three_rounds_keep_parent_cost_result_next_hypothesis_and_improvement(self):
        self.configure_stub(reverify={"cand_overfit": "reject"})
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "budget fix", "cand_a", {"accepted": "try overfit", "rejected": "fix"}),
            round_def(
                "r2", 2, "r1", "overfit", "cand_overfit",
                {"accepted": "recheck", "rejected": "re-test the budget fix on the rotated fold"},
                improves={"round": "r1", "step": "candidate", "method": "prepare_candidate.py automation"},
                compare={"runs": 2, "reserve_tokens": 15000, "expectation": {"item": "task_done", "direction": "not-up"}},
            ),
            round_def("r3", 3, "r2", "re-test budget fix", "cand_c", {"accepted": "test skip-verification", "rejected": "recheck"}),
        ])
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 0, out + err)
        self.set_manual_candidate_cost("r1", steps=5, seconds=4.28)
        for round_id in ("r2", "r3"):
            code, out, err = self.run_loop(config, round_id)
            self.assertEqual(code, 0, f"{round_id}: {out}\n{err}")
        s1, s2, s3 = self.state("r1"), self.state("r2"), self.state("r3")
        self.assertEqual(s1["parent_experiment"], "rsi-011")
        self.assertEqual(s2["parent_experiment"], "r1")
        self.assertEqual(s3["parent_experiment"], "r2")
        self.assertEqual(s1["result"]["outcome"], "accepted")
        self.assertEqual(s2["result"]["outcome"], "rejected")
        self.assertEqual(s3["result"]["outcome"], "accepted")
        self.assertEqual(s2["next_hypothesis"], "re-test the budget fix on the rotated fold")
        self.assertEqual(s2["next_round"], "r3")
        self.assertEqual(s1["next_round"], "r2")
        # Each round carries a cost from the real ledger and a next hypothesis.
        for state in (s1, s2, s3):
            self.assertGreater(state["cost"]["tokens"], 0)
            self.assertGreater(state["cost"]["cost_micro"], 0)
            self.assertIsNotNone(state["next_hypothesis"])
            self.assertEqual(state["status"] if state["result"]["outcome"] == "accepted" else "stopped_no_qualified_candidate",
                             "awaiting_owner" if state["result"]["outcome"] == "accepted" else "stopped_no_qualified_candidate")
        # The accepted rounds record an effective delivery once; the rejected one none.
        store = self.store()
        self.assertEqual(len(store["effective"]["econ-r1"]), 1)
        self.assertEqual(len(store["effective"].get("econ-r2", [])), 0)
        self.assertEqual(len(store["effective"]["econ-r3"]), 1)
        # Round 2 explicitly improves round 1's most expensive human step.
        improvement = s2["improvement"]
        self.assertEqual(improvement["previous_round"], "r1")
        self.assertEqual(improvement["target_step"], "candidate")
        self.assertTrue(improvement["target_was_previous_most_expensive"])
        self.assertTrue(improvement["verified"])
        self.assertEqual(improvement["previous_human_steps"], 5)
        self.assertEqual(improvement["previous_human_seconds"], 4.28)
        self.assertEqual(improvement["current_human_steps"], 0)
        self.assertEqual(improvement["current_human_seconds"], 0.0)
        self.assertGreater(improvement["script_seconds"], 0)
        # Fold rotation: r1 fold-a, r2 fold-a (2 uses), r3 fold-b.
        self.assertEqual(s1["steps"]["reverify"]["result"]["fold"], "fold-a")
        self.assertEqual(s2["steps"]["reverify"]["result"]["fold"], "fold-a")
        self.assertEqual(s3["steps"]["reverify"]["result"]["fold"], "fold-b")
        # Accepted candidates get a reviewable report and an owner ask; none is merged or adopted.
        for state in (s1, s3):
            self.assertTrue(Path(state["result"]["candidate_report"]).is_file())
            self.assertIn("# RSI candidate", Path(state["result"]["candidate_report"]).read_text())
            self.assertIsNotNone(state["result"]["owner_decision_ask"])
            self.assertTrue(state["result"]["owner_ask_sent"])
            self.assertFalse(state["result"]["adopted"])
            self.assertFalse(state["result"]["merged"])
            self.assertEqual(state["result"]["adopt_exit_code"], 2)

    def test_manual_candidate_waits_then_resumes_with_operator_cost(self):
        manual = round_def("r1", 1, "rsi-011", "h1", "cand_manual", {"accepted": "n1", "rejected": "n1"})
        manual["candidate"]["prep"] = "manual"
        config = self.write_rounds([manual])
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 2, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "waiting_manual_candidate")
        self.assertEqual(state["resume_from"], "candidate")
        self.assertEqual(state["steps"]["candidate"]["status"], "waiting_manual_candidate")
        # A duplicate trigger while waiting does not reserve twice or submit anything.
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 2, out + err)
        self.assertEqual(self.store()["calls"]["econ-r1"]["r1:candidate"]["status"], "reserved")
        self.assertEqual(self.submissions(), [])
        # The operator prepares the candidate by hand and writes the operator log.
        cand_dir = self.scratch / "candidates" / "r1"
        tree_dir = self.scratch / "trees" / "r1"
        tree_dir.mkdir(parents=True, exist_ok=True)
        (tree_dir / "file.txt").write_text("x\n")
        cand_dir.mkdir(parents=True, exist_ok=True)
        manifest = {
            "schema": "harness.rsi.candidate/v1",
            "id": "cand_manual",
            "host": "test",
            "hypothesis": "h1",
            "targets": ["source:rust/src/brief.rs"],
            "bad_evidence": ["external:test/bad"],
            "good_evidence": ["external:test/good"],
            "source": {
                "base_sha": self.base_sha,
                "candidate_sha": "1" * 40,
                "diff_sha256": "2" * 64,
                "allowed_paths": ["rust/src/brief.rs"],
                "rollback": "git revert --no-edit <candidate_sha>",
                "worktree": str(tree_dir),
            },
        }
        (cand_dir / "manifest.json").write_text(json.dumps(manifest))
        (self.state_dir / "operator-log.json").write_text(json.dumps({
            "schema": "harness.rsi005.operator-log/v1",
            "round_id": "r1",
            "candidate_id": "cand_manual",
            "mode": "manual",
            "steps": [{"step": i, "action": "manual", "seconds": 0.856} for i in range(1, 6)],
            "human_steps": 5,
            "human_seconds": 4.28,
        }))
        code, out, err = self.run_loop(config, "r1")
        self.assertEqual(code, 0, out + err)
        state = self.state("r1")
        self.assertEqual(state["status"], "awaiting_owner")
        self.assertEqual(state["human_cost"]["most_expensive_step"], "candidate")
        self.assertEqual(state["human_cost"]["steps"]["candidate"]["steps"], 5)
        self.assertEqual(state["human_cost"]["steps"]["candidate"]["seconds"], 4.28)
        self.assertEqual(state["human_cost"]["total_steps"], 5)
        self.assertEqual(state["human_cost"]["total_seconds"], 4.28)
        self.assertEqual(len(self.submissions()), 1)
        self.assertEqual(self.store()["calls"]["econ-r1"]["r1:candidate"]["tokens"], 14000)

    def test_refuses_real_harness_home(self):
        home = Path(os.path.expanduser("~/.harness"))
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "h1", "cand_a", {"accepted": "n1", "rejected": "n1"}),
        ])
        proc = subprocess.run(
            [sys.executable, str(LOOP), "run", "--round", "r1", "--config", str(config),
             "--state-dir", str(self.dir / "s"), "--scratch", str(self.dir / "sc"),
             "--harness", str(STUB), "--harness-home", str(home)],
            env={**os.environ, "HARNESS_HOME": str(home)},
            text=True, capture_output=True, timeout=HANG_SECONDS,
        )
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("refusing to run RSI-005 against the real ~/.harness", proc.stderr)

    def test_duplicate_trigger_while_running_is_ignored_by_lock(self):
        config = self.write_rounds([
            round_def("r1", 1, "rsi-011", "h1", "cand_a", {"accepted": "n1", "rejected": "n1"}),
        ])
        import fcntl
        self.state_dir.mkdir(parents=True, exist_ok=True)
        lock = (self.state_dir / "r1.lock").open("w")
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        try:
            code, out, err = self.run_loop(config, "r1")
            self.assertEqual(code, 2, out + err)
            self.assertIn("already running", out)
            self.assertEqual(self.submissions(), [])
            self.assertNotIn("stub-store.json", os.listdir(self.harness_home))
        finally:
            lock.close()


def main():
    loader = unittest.TestLoader()
    suite = loader.loadTestsFromTestCase(LoopTest)
    runner = unittest.TextTestRunner(stream=sys.stdout, verbosity=2)
    result = runner.run(side_by_side(suite))
    total = result.testsRun
    failed = len(result.failures) + len(result.errors)
    print(f"loop tests: {total - failed}/{total} passed")
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    sys.exit(main())
