"""Model tiers, delegation and the outer loop: any model, any agent CLI, held to the same Definition of Done."""
from __future__ import annotations

import json
import os
import sys

from harness import config, evidence, paths, route, tasks
from tests import support


class FakeAgent(support.Sandbox):
    """A sandbox whose flash tier is a scripted program instead of a real model."""

    project = True

    def setUp(self):
        super().setUp()
        self.calls = self.tmp / "calls"
        self.calls.mkdir()
        self.agent = self.tmp / "fake-agent"
        self.script("")
        engineer = paths.engineer_config()
        config.set_value(engineer, "tiers.flash", "agent", "fake")
        config.set_value(engineer, "tiers.flash", "model", "tiny-1")
        config.set_value(engineer, "runners.fake", "command", [str(self.agent), "{prompt}", "{model}"])

    def script(self, body: str) -> None:
        """What the fake agent does on each call; ``$N`` is the call number, ``$H`` runs harness."""
        self.agent.write_text(
            "#!/bin/sh\n"
            "N=$(( $(ls '%(calls)s' | grep -c prompt) + 1 ))\n"
            "printf '%%s' \"$1\" > '%(calls)s'/$N.prompt\n"
            "printf '%%s' \"$2\" > '%(calls)s'/$N.model\n"
            "env | grep '^HARNESS_' | sort > '%(calls)s'/$N.env\n"
            "H() { '%(python)s' '%(launcher)s' \"$@\"; }\n"
            "%(body)s\n" % {"calls": self.calls, "python": sys.executable, "launcher": support.LAUNCHER, "body": body},
            encoding="utf-8")
        self.agent.chmod(0o755)

    def call(self, number: int, part: str) -> str:
        return (self.calls / ("%d.%s" % (number, part))).read_text(encoding="utf-8")

    def count(self) -> int:
        return len(list(self.calls.glob("*.prompt")))


class RoutingTest(FakeAgent):
    def test_thinking_roles_go_to_the_flagship_and_doing_roles_to_the_flash_tier(self):
        for role in ("architect", "planner", "reviewer", "debugger"):
            self.assertEqual(route.resolve(role)["tier"], "flagship", role)
        for role in ("coder", "tester", "runner", "scribe"):
            self.assertEqual(route.resolve(role)["tier"], "flash", role)

    def test_the_tiers_are_configuration_not_code(self):
        target = route.resolve("coder")
        self.assertEqual((target["agent"], target["model"]), ("fake", "tiny-1"))
        out = self.ok("route").out
        self.assertIn("fake / tiny-1", out)
        self.assertIn("claude / opus", out)

    def test_a_role_can_be_moved_to_another_tier(self):
        config.set_value(paths.engineer_config(), "roles", "tester", "flagship")
        self.assertEqual(route.resolve("tester")["tier"], "flagship")

    def test_an_unknown_role_is_an_error_that_lists_the_known_ones(self):
        result = self.run_cli("route", "wizard")
        self.assertEqual(result.code, 1)
        self.assertIn("coder", result.err)

    def test_a_runner_without_a_prompt_placeholder_is_refused(self):
        config.set_value(paths.engineer_config(), "runners.fake", "command", [str(self.agent)])
        self.new_task("Add retry", "--dod", "x")
        result = self.run_cli("delegate", "--role", "coder", "write the retry")
        self.assertEqual(result.code, 1)
        self.assertIn("{prompt}", result.err)

    def test_an_agent_without_a_runner_says_how_to_add_one(self):
        config.set_value(paths.engineer_config(), "tiers.flash", "agent", "dsh")
        self.new_task("Add retry", "--dod", "x")
        result = self.run_cli("delegate", "--role", "coder", "write the retry")
        self.assertEqual(result.code, 1)
        self.assertIn("[runners.dsh]", result.err)


class DelegateTest(FakeAgent):
    def test_a_dry_run_shows_the_work_order_and_starts_nothing(self):
        task = self.new_task("Add retry", "--due", "3h", "--dod", "Retries proven", "--goal", "No double charges")
        out = self.ok("delegate", "--role", "coder", "--dry-run", "Write retry.py with three attempts").out
        self.assertEqual(self.count(), 0)
        for expected in ("flash tier (fake / tiny-1)", "WORK ORDER", "role: coder", task, "No double charges",
                         "Write retry.py with three attempts", "D1 Retries proven",
                         ".harness/tasks/%s/HANDOFF.md" % task, "RESULT: done | partial | blocked", "CHANGED:",
                         "EVIDENCE:", "OPEN:"):
            self.assertIn(expected, out)
        self.assertNotIn(str(self.repo), out.split("WORK ORDER", 1)[1], "a work order uses workspace-relative paths")

    def test_the_worker_runs_on_the_flash_tier_and_knows_it_is_delegated(self):
        self.new_task("Add retry", "--dod", "Retries proven")
        self.script("echo 'RESULT: done'; echo 'CHANGED: retry.py'")
        result = self.run_cli("delegate", "--role", "coder", "--quiet", "Write retry.py")
        self.assertEqual(result.code, 0, result)
        self.assertEqual(self.call(1, "model"), "tiny-1")
        self.assertIn("Write retry.py", self.call(1, "prompt"))
        env = self.call(1, "env")
        self.assertIn("HARNESS_DELEGATED=1", env)
        self.assertIn("HARNESS_ROLE=coder", env)
        self.assertNotIn("HARNESS_DELEGATED", os.environ, "the mark must not leak into the caller's session")

    def test_what_the_worker_said_is_kept_as_evidence_and_called_a_claim(self):
        task = self.new_task("Add retry", "--dod", "Retries proven")
        self.script("echo 'RESULT: partial'; echo 'OPEN: the backoff test is flaky'")
        out = self.run_cli("delegate", "--role", "tester", "--quiet", "Run the retry tests").out
        self.assertIn("the backoff test is flaky", out)
        self.assertIn("a claim, not a proof", out)
        entry = evidence.entries(self.project_object(), task_id=task)[-1]
        self.assertEqual(entry["label"], "delegate-tester")

    def test_the_workers_exit_code_comes_back(self):
        self.new_task("Add retry", "--dod", "x")
        self.script("exit 9")
        self.assertEqual(self.run_cli("delegate", "--role", "coder", "--quiet", "do it").code, 9)

    def test_a_thinking_role_is_sent_to_the_flagship_runner(self):
        self.new_task("Add retry", "--dod", "x")
        out = self.ok("delegate", "--role", "reviewer", "--dry-run", "Review the retry change").out
        self.assertIn("flagship tier (claude / opus)", out)
        self.assertIn("Verdict ACCEPT or REWORK", out)

    def test_a_short_deadline_is_stated_in_the_order(self):
        self.new_task("Hotfix", "--due", "20m", "--dod", "x")
        out = self.ok("delegate", "--role", "coder", "--dry-run", "patch it").out
        self.assertIn("Time is short", out)


class DriveTest(FakeAgent):
    FINISH = ("echo work > retry.txt && git add -A && git commit -q -m 'add retry' && git push -q && "
              "H checkpoint -m 'three attempts with jitter' >/dev/null && "
              "H dod attest D1 --evidence 'ran the integration test' >/dev/null && "
              "H done --summary 'Retries added by the worker'")

    def test_the_loop_keeps_the_agent_on_the_task_until_it_is_closed(self):
        task = self.new_task("Add retry", "--dod", "Retries proven")
        self.script('if [ "$N" -ge 2 ]; then %s; else echo "thinking..."; fi' % self.FINISH)
        result = self.run_cli("drive", "--quiet")
        self.assertEqual(result.code, 0, result)
        self.assertEqual(self.count(), 2)
        self.assertEqual(tasks.load(self.project_object(), task)["state"], "done")
        self.assertIn("is done after 2 pass(es)", result.out)

    def test_every_pass_is_told_what_is_still_open(self):
        task = self.new_task("Add retry", "--dod", "Retries proven", "--check", "File :: test -f retry.txt")
        self.script("true")
        self.run_cli("drive", "--quiet", "--max-iterations", "1")
        prompt = self.call(1, "prompt")
        for expected in ("[harness] Continue task %s" % task, "pass 1 of 1", "D1 Retries proven", "D2 File",
                         "harness done --summary", "harness task block", "harness checkpoint"):
            self.assertIn(expected, prompt)
        self.assertIn("HARNESS_DRIVEN=1", self.call(1, "env"))

    def test_an_agent_that_never_finishes_ends_stalled_and_the_human_is_told(self):
        task = self.new_task("Add retry", "--dod", "Retries proven")
        sink = self.tmp / "notified.jsonl"
        config.set_value(paths.engineer_config(), "notify", "command", "cat >> %s; echo >> %s" % (sink, sink))
        self.script("echo 'still working on it'")
        result = self.run_cli("drive", "--quiet", "--max-iterations", "3")
        self.assertEqual(result.code, 2)
        self.assertEqual(self.count(), 3)
        self.assertEqual(tasks.load(self.project_object(), task)["state"], "stalled")
        event = json.loads(sink.read_text(encoding="utf-8").splitlines()[0])
        self.assertEqual((event["kind"], event["task"]), ("stalled", task))

    def test_a_task_the_agent_blocked_stops_the_loop_at_once(self):
        task = self.new_task("Rotate key", "--dod", "Key rotated")
        self.script("H task block --reason 'the console wants a login' --need 'the vendor login' >/dev/null")
        result = self.run_cli("drive", "--quiet", "--max-iterations", "5")
        self.assertEqual(result.code, 2)
        self.assertEqual(self.count(), 1, "a blocked task is the human's move: no further passes")
        self.assertEqual(tasks.load(self.project_object(), task)["state"], "blocked")

    def test_a_runner_that_cannot_start_is_reported_not_retried(self):
        self.new_task("Add retry", "--dod", "x")
        config.set_value(paths.engineer_config(), "runners.fake", "command", [str(self.tmp / "missing"), "{prompt}"])
        result = self.run_cli("drive", "--quiet", "--max-iterations", "4")
        self.assertEqual(result.code, 2)
        self.assertIn("did not start", result.out)
        self.assertIn("after 1 pass(es)", result.out)

    def test_a_stalled_task_is_taken_up_again_by_the_next_drive(self):
        task = self.new_task("Add retry", "--dod", "Retries proven")
        self.script("true")
        self.run_cli("drive", "--quiet", "--max-iterations", "1")
        self.assertEqual(tasks.load(self.project_object(), task)["state"], "stalled")
        self.script(self.FINISH)
        self.assertEqual(self.run_cli("drive", "--quiet", "--task", task).code, 0)

    def test_the_flagship_can_hold_the_loop_too(self):
        self.new_task("Design the cache", "--dod", "x")
        config.set_value(paths.engineer_config(), "tiers.flagship", "agent", "fake")
        config.set_value(paths.engineer_config(), "tiers.flagship", "model", "big-9")
        self.script("true")
        self.run_cli("drive", "--quiet", "--role", "architect", "--max-iterations", "1")
        self.assertEqual(self.call(1, "model"), "big-9")


if __name__ == "__main__":
    import unittest

    unittest.main()
