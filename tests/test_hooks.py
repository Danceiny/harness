"""Hooks: what the agent tool hears from harness at each event of a session."""
from __future__ import annotations

import json

from harness import auth, config, evidence, hooks, inbox, paths, tasks
from tests import support

FORCE_PUSH = {"tool_name": "Bash", "tool_input": {"command": "git push --force origin main"}}


class StayingOutOfTheWayTest(support.Sandbox):
    def setUp(self):
        super().setUp()
        self.make_repo(adopt=False)

    def test_every_hook_is_silent_in_a_repository_that_has_not_adopted_harness(self):
        for event in hooks.EVENTS:
            with self.subTest(event=event):
                result = self.hook(event, dict(FORCE_PUSH, prompt="hello", last_assistant_message="x" * 5000))
                self.assertEqual((result.code, result.out, result.err), (0, "", ""))
        self.assertFalse((self.repo / ".harness").exists(), "a hook must never adopt a repository by itself")

    def test_the_kill_switch_silences_an_adopted_repository_too(self):
        self.ok("init", "--verify", "true", "--id", "demo")
        self.new_task("Open work", "--dod", "Something to prove")
        self.assertEqual(self.hook("stop").code, 2)
        off = self.hook("stop", env={"HARNESS_HOOKS": "off"})
        self.assertEqual((off.code, off.out, off.err), (0, "", ""))


class FailingOpenTest(support.Sandbox):
    project = True

    def test_input_that_is_not_json_does_not_break_the_agent(self):
        for raw in ("", "not json", "[1, 2]", "{\"cwd\": 5", "null"):
            with self.subTest(raw=raw):
                self.assertEqual(self.hook("stop", raw=raw).code, 0)

    def test_an_unknown_event_is_ignored_rather_than_a_usage_error(self):
        self.assertEqual(self.launch("hook", "no-such-event", stdin="{}").code, 0)
        self.assertEqual(self.launch("hook", stdin="{}").code, 0)
        self.assertEqual(self.launch("hook", "stop", "--no-such-option", stdin="{}").code, 0)

    def test_a_crash_inside_a_hook_is_swallowed_and_shows_up_in_doctor(self):
        original = hooks._HANDLERS["stop"]

        def explode(run):
            raise RuntimeError("boom")

        hooks._HANDLERS["stop"] = explode
        try:
            result = self.hook("stop")
        finally:
            hooks._HANDLERS["stop"] = original
        self.assertEqual((result.code, result.err), (0, ""))
        errors = (paths.journal_dir() / "hook-errors.jsonl").read_text(encoding="utf-8")
        self.assertIn("boom", errors)
        self.assertIn("hook error", self.run_cli("doctor").out)

    def test_the_tools_own_event_name_selects_the_handler(self):
        self.new_task("Open work", "--dod", "Something to prove")
        result = self.hook("auto", {"hook_event_name": "Stop"}, agent="auto")
        self.assertEqual(result.code, 2)


class SessionStartTest(support.Sandbox):
    project = True

    def test_the_brief_says_who_you_are_and_what_is_in_hand(self):
        task = self.new_task("Add retry", "--due", "3h", "--dod", "Retries proven")
        out = self.hook("session-start", {"source": "startup"}).out
        self.assertIn("Ada", out)
        self.assertIn(task, out)
        self.assertIn("Retries proven", out)
        self.assertIn("sprint", out)

    def test_a_resumed_session_is_told_to_read_the_handoff(self):
        task = self.new_task("Add retry")
        out = self.hook("session-start", {"source": "resume"}).out
        self.assertIn(".harness/tasks/%s/HANDOFF.md" % task, out)

    def test_a_delegated_worker_gets_no_brief(self):
        self.new_task("Add retry")
        result = self.hook("session-start", env={"HARNESS_DELEGATED": "1"})
        self.assertEqual((result.code, result.out), (0, ""))

    def test_without_a_task_the_brief_says_how_to_start_one(self):
        out = self.hook("session-start").out
        self.assertIn("harness task new", out)


class PromptTest(support.Sandbox):
    project = True

    def test_every_human_message_is_logged_and_must_be_triaged(self):
        out = self.hook("prompt", {"prompt": "Please add a retry to the payment client by Friday"}).out
        messages = inbox.messages(self.project_object())
        self.assertEqual([m["id"] for m in messages], ["M-1"])
        self.assertEqual(messages[0]["text"], "Please add a retry to the payment client by Friday")
        self.assertIn("M-1", out)
        self.assertIn("harness inbox triage", out)
        self.assertIn("harness task new", out)

    def test_the_line_says_which_message_this_is_and_which_are_still_open_from_before(self):
        first = self.hook("prompt", {"prompt": "Please add retries to the payment client"}).out
        self.assertIn("This message is M-1.", first)
        self.assertIn("Say what it is", first)
        second = self.hook("prompt", {"prompt": "Also log every attempt"}).out
        self.assertIn("This message is M-2; still untriaged from before: M-1.", second)
        self.assertIn("Say what each is", second)
        self.assertIn("harness inbox triage M-1 M-2 --kind", second)

    def test_the_line_carries_the_time_and_the_task(self):
        task = self.new_task("Add retry", "--due", "30m")
        out = self.hook("prompt", {"prompt": "how is it going?"}).out
        self.assertIn("[harness] now ", out)
        self.assertIn(task, out)
        self.assertIn("blitz", out)

    def test_text_harness_injected_itself_is_not_a_human_message(self):
        self.hook("prompt", {"prompt": "[harness] Do not stop here."})
        self.assertEqual(inbox.messages(self.project_object()), [])

    def test_a_delegated_worker_does_not_write_to_the_humans_inbox(self):
        result = self.hook("prompt", {"prompt": "do the thing"}, env={"HARNESS_DELEGATED": "1"})
        self.assertEqual(result.out, "")
        self.assertEqual(inbox.messages(self.project_object()), [])

    def test_a_message_that_is_only_an_approval_is_triaged_by_itself(self):
        self.hook("pre-tool", dict(FORCE_PUSH, tool_use_id="t1"), agent="codex")
        request = auth.pending(self.project_object())[0]["id"]
        self.hook("prompt", {"prompt": "approve %s" % request})
        message = inbox.messages(self.project_object())[-1]
        self.assertEqual(message["kind"], "decision")
        self.assertEqual(self.hook("stop").code, 0, "nothing left to triage, nothing in hand")

    def test_an_approval_with_more_to_say_still_needs_triage(self):
        self.hook("pre-tool", dict(FORCE_PUSH, tool_use_id="t1"), agent="codex")
        request = auth.pending(self.project_object())[0]["id"]
        self.hook("prompt", {"prompt": "approve %s\nand after that also rename the service" % request})
        self.assertEqual(auth.get_request(request)["state"], "approved")
        self.assertEqual(len(inbox.untriaged(self.project_object())), 1)

    def test_only_a_line_that_is_nothing_but_the_decision_counts(self):
        """A yes that cannot be undone is never read out of a sentence that might mean no."""
        self.hook("pre-tool", dict(FORCE_PUSH, tool_use_id="t1"), agent="codex")
        request = auth.pending(self.project_object())[0]["id"]
        for sentence in ("do not approve %s", "should I approve %s?", "approve %s only if the tests pass",
                         "I will not say yes %s", "the agent wrote: approve %s", "> approve %s",
                         "approve %s and also the next one"):
            with self.subTest(sentence=sentence):
                self.hook("prompt", {"prompt": sentence % request})
                self.assertEqual(auth.get_request(request)["state"], "pending")


class StopGateTest(support.Sandbox):
    project = True

    def test_stopping_with_open_acceptance_items_is_refused(self):
        task = self.new_task("Add retry", "--dod", "Retries proven", "--check", "File :: test -f retry.txt")
        result = self.hook("stop")
        self.assertEqual(result.code, 2)
        self.assertEqual(result.out, "")
        for expected in ("[harness] Do not stop here.", task, "D1", "D2", "harness dod check", "harness task block"):
            self.assertIn(expected, result.err)

    def test_stopping_with_an_untriaged_message_is_refused_even_without_a_task(self):
        self.hook("prompt", {"prompt": "Can you look at the flaky login test?"})
        result = self.hook("stop")
        self.assertEqual(result.code, 2)
        self.assertIn("M-1", result.err)
        self.ok("inbox", "triage", "M-1", "--kind", "question", "--note", "wants a diagnosis of the flaky login test")
        self.assertEqual(self.hook("stop").code, 0)

    def test_a_finished_task_lets_the_agent_stop(self):
        self.new_task("Add retry", "--dod", "Retries proven")
        self.ok("checkpoint", "-m", "done the thing")
        self.ok("dod", "attest", "D1", "--evidence", "integration test passes against the sandbox")
        self.commit("work")
        self.ok("done", "--summary", "Retry added")
        result = self.hook("stop")
        self.assertEqual((result.code, result.err), (0, ""))

    def test_a_blocked_task_lets_the_agent_stop(self):
        self.new_task("Rotate key", "--dod", "Key rotated")
        self.ok("task", "block", "--reason", "The vendor console needs a login", "--need", "the vendor login")
        self.assertEqual(self.hook("stop").code, 0)

    def test_the_human_saying_stop_pauses_the_task_and_releases_the_agent(self):
        task = self.new_task("Add retry", "--dod", "Retries proven")
        self.hook("prompt", {"prompt": "stop, drop this for now"})
        self.assertEqual(self.hook("stop").code, 2)
        self.ok("inbox", "triage", "M-1", "--kind", "stop")
        self.assertEqual(self.hook("stop").code, 0)
        self.assertEqual(tasks.load(self.project_object(), task)["state"], "paused")

    def test_a_delegated_worker_is_not_held_by_the_owners_task(self):
        self.new_task("Add retry", "--dod", "Retries proven")
        self.assertEqual(self.hook("stop", env={"HARNESS_DELEGATED": "1"}).code, 0)

    def test_enforcement_can_be_switched_off_by_the_engineer(self):
        self.new_task("Add retry", "--dod", "Retries proven")
        config.set_value(paths.engineer_config(), "stop", "enforce", False)
        self.assertEqual(self.hook("stop").code, 0)

    def test_pushing_against_the_same_wall_with_no_work_in_between_ends_in_a_stall_not_a_loop(self):
        task = self.new_task("Add retry", "--dod", "Retries proven")
        sink = self.tmp / "notified.jsonl"
        config.set_value(paths.engineer_config(), "notify", "command", "cat >> %s; echo >> %s" % (sink, sink))
        codes = [self.hook("stop").code for _ in range(4)]
        self.assertEqual(codes, [2, 2, 2, 0], "three refusals without a single tool call in between, then release")
        self.assertEqual(tasks.load(self.project_object(), task)["state"], "stalled")
        events = [json.loads(line) for line in sink.read_text(encoding="utf-8").splitlines() if line.strip()]
        self.assertEqual([event["kind"] for event in events], ["stalled"])
        self.assertTrue(events[0]["urgent"])
        self.assertEqual(events[0]["task"], task)

    def test_work_between_stops_keeps_the_gate_closed(self):
        self.new_task("Add retry", "--dod", "Retries proven")
        codes = []
        for round_number in range(6):
            codes.append(self.hook("stop").code)
            self.hook("post-tool", {"tool_name": "Bash", "tool_use_id": "u%d" % round_number})
        self.assertEqual(codes, [2] * 6, "the agent is working: keep holding it to the task")

    def test_a_human_message_starts_a_new_stretch(self):
        self.new_task("Add retry", "--dod", "Retries proven")
        self.assertEqual([self.hook("stop").code for _ in range(3)], [2, 2, 2])
        self.hook("prompt", {"prompt": "[harness] keep going"})
        self.assertEqual(self.hook("stop").code, 2, "the count starts over when the human speaks")

    def test_a_long_final_message_that_buries_the_conclusion_is_sent_back_once(self):
        wall = ("First I looked at the logs and then I looked at the code and then I compared them. " * 30)
        first = self.hook("stop", {"last_assistant_message": wall})
        self.assertEqual(first.code, 2)
        self.assertIn("not a pyramid", first.err)
        second = self.hook("stop", {"last_assistant_message": wall})
        self.assertEqual(second.code, 0, "one nudge, not a loop")

    def test_a_short_answer_is_never_linted(self):
        self.assertEqual(self.hook("stop", {"last_assistant_message": "Yes — it is on line 12."}).code, 0)

    def test_a_proper_pyramid_passes(self):
        message = ("**Retries are in and the payment client no longer double-charges.**\n\n"
                   "- **Three attempts with jitter**, only on idempotent calls.\n"
                   "- **Proven** by the new integration test against the sandbox.\n\n" + "Detail. " * 150)
        self.assertEqual(self.hook("stop", {"last_assistant_message": message}).code, 0)


class PreToolTest(support.Sandbox):
    project = True

    def test_ordinary_work_passes_without_a_word_or_a_record(self):
        for payload in ({"tool_name": "Bash", "tool_input": {"command": "make test"}},
                        {"tool_name": "Edit", "tool_input": {"file_path": str(self.repo / "app.txt")}},
                        {"tool_name": "Read", "tool_input": {"file_path": "/etc/hosts"}},
                        {"tool_name": "mcp__github__create_issue", "tool_input": {"title": "x"}}):
            with self.subTest(tool=payload["tool_name"]):
                result = self.hook("pre-tool", payload)
                self.assertEqual((result.code, result.out, result.err), (0, "", ""))
        self.assertEqual(auth.requests(self.project_object(), states=("pending", "approved", "used")), [])

    def test_a_tool_without_native_prompts_gets_a_refusal_it_can_act_on(self):
        result = self.hook("pre-tool", dict(FORCE_PUSH, tool_use_id="t1"), agent="codex")
        self.assertEqual(result.code, 2)
        request = auth.pending(self.project_object())[0]["id"]
        for expected in ("Not run", "cannot be undone", request, "approve %s" % request, "data-loss",
                         "Do not rephrase the command"):
            self.assertIn(expected, result.err)

    def test_how_long_to_wait_depends_on_the_clock(self):
        self.new_task("Hotfix", "--due", "30m")
        blitz = self.hook("pre-tool", dict(FORCE_PUSH, tool_use_id="t1"), agent="codex").err
        self.assertIn("Do not wait for the answer", blitz)
        self.ok("task", "due", "3d")
        deep = self.hook("pre-tool", dict(FORCE_PUSH, tool_use_id="t2"), agent="codex").err
        self.assertIn("harness auth wait", deep)

    def test_claude_code_asks_through_its_own_prompt_when_the_human_is_there(self):
        self.hook("prompt", {"prompt": "push it"})
        result = self.hook("pre-tool", dict(FORCE_PUSH, tool_use_id="t1"), agent="claude")
        self.assertEqual((result.code, result.err), (0, ""))
        decision = json.loads(result.out)["hookSpecificOutput"]
        self.assertEqual(decision["permissionDecision"], "ask")
        self.assertEqual(decision["hookEventName"], "PreToolUse")
        self.assertIn("cannot be undone", decision["permissionDecisionReason"])

    def test_a_native_prompt_the_human_allowed_counts_as_an_approval(self):
        self.hook("prompt", {"prompt": "push it"})
        for round_number in range(3):
            tool_use = "t%d" % round_number
            self.hook("pre-tool", dict(FORCE_PUSH, tool_use_id=tool_use), agent="claude")
            said = self.hook("post-tool", dict(FORCE_PUSH, tool_use_id=tool_use), agent="claude")
        self.assertIn("standing grant", said.out)
        self.assertEqual(len(auth.grants()), 1)
        silent = self.hook("pre-tool", dict(FORCE_PUSH, tool_use_id="t9"), agent="claude")
        self.assertEqual((silent.code, silent.out), (0, ""))

    def test_a_native_prompt_that_never_ran_is_not_an_approval(self):
        self.hook("prompt", {"prompt": "push it"})
        for round_number in range(2):
            self.hook("pre-tool", dict(FORCE_PUSH, tool_use_id="a%d" % round_number), agent="claude")
            self.hook("post-tool", dict(FORCE_PUSH, tool_use_id="a%d" % round_number), agent="claude")
        self.assertEqual(list(auth.streaks().values()), [2])
        self.hook("pre-tool", dict(FORCE_PUSH, tool_use_id="declined"), agent="claude")
        self.hook("prompt", {"prompt": "no, not that one"})  # the tool never ran: the human said no
        self.assertEqual(auth.streaks(), {}, "a prompt the human did not allow restarts the count")
        self.assertEqual(auth.grants(), [])

    def test_no_native_prompt_when_nobody_is_there_to_click(self):
        """Headless, unattended and delegated runs must get a refusal, never a dialog nobody sees."""
        self.hook("prompt", {"prompt": "push it"})
        for name, env in (("driven", {"HARNESS_DRIVEN": "1"}), ("delegated", {"HARNESS_DELEGATED": "1"}),
                          ("headless", {"CLAUDE_CODE_ENTRYPOINT": "sdk-cli"})):
            with self.subTest(case=name):
                result = self.hook("pre-tool", dict(FORCE_PUSH, tool_use_id=name), agent="claude", env=env)
                self.assertEqual(result.code, 2)
                self.assertEqual(result.out, "")

    def test_no_native_prompt_when_the_human_has_been_away(self):
        with self.at("2026-03-01T00:00:00Z"):
            self.hook("prompt", {"prompt": "push it when the build is green"})
        with self.at("2026-03-01T03:00:00Z"):
            result = self.hook("pre-tool", dict(FORCE_PUSH, tool_use_id="t1"), agent="claude")
        self.assertEqual(result.code, 2)

    def test_tampering_with_the_authority_is_refused_outright(self):
        result = self.hook("pre-tool", {"tool_name": "Bash", "tool_input": {"command": "harness auth approve R-1"}})
        self.assertEqual(result.code, 2)
        self.assertIn("Only the human", result.err)
        self.assertEqual(auth.pending(self.project_object()), [], "a refusal is not a request")

    def test_an_approval_request_reaches_the_notify_channel(self):
        sink = self.tmp / "notified.jsonl"
        config.set_value(paths.engineer_config(), "notify", "command", "cat >> %s; echo >> %s" % (sink, sink))
        self.hook("pre-tool", dict(FORCE_PUSH, tool_use_id="t1"), agent="codex")
        event = json.loads(sink.read_text(encoding="utf-8").splitlines()[0])
        self.assertEqual((event["kind"], event["project"], event["urgent"]), ("approval", "demo", True))
        self.assertEqual(event["request"], auth.pending(self.project_object())[0]["id"])
        self.assertIn("git push --force origin main", event["body"])


class CompactionAndEndTest(support.Sandbox):
    project = True

    def test_before_compaction_claude_is_told_what_must_survive(self):
        task = self.new_task("Add retry", "--dod", "Retries proven")
        self.hook("prompt", {"prompt": "also log the attempt number"})
        out = self.hook("pre-compact", {"trigger": "auto"}).out
        for expected in (task, "HANDOFF.md", "Retries proven", "M-1", "harness brief"):
            self.assertIn(expected, out)

    def test_other_tools_get_nothing_at_compaction(self):
        self.new_task("Add retry")
        self.assertEqual(self.hook("pre-compact", agent="codex").out, "")

    def test_the_transcript_is_kept_with_the_evidence_when_the_session_ends(self):
        transcript = self.tmp / "session.jsonl"
        transcript.write_text('{"role": "user"}\n', encoding="utf-8")
        self.hook("session-start", {"transcript_path": str(transcript)})
        self.hook("session-end", {"reason": "exit"})
        kept = list(evidence._store(self.project_object()).rglob("S1.jsonl"))
        self.assertEqual(len(kept), 1, "the trajectory of the session must outlive the tool's own copy")
        self.assertEqual(kept[0].read_text(encoding="utf-8"), '{"role": "user"}\n')


class LauncherTest(support.Sandbox):
    project = True

    def test_the_real_launcher_speaks_the_same_dialect(self):
        self.new_task("Add retry", "--dod", "Retries proven")
        payload = json.dumps({"session_id": "S9", "cwd": str(self.repo), "hook_event_name": "Stop"})
        result = self.launch("hook", "stop", "--agent", "claude", stdin=payload, cwd=self.tmp)
        self.assertEqual(result.code, 2)
        self.assertIn("Do not stop here", result.err)
        self.assertEqual(result.out, "")


if __name__ == "__main__":
    import unittest

    unittest.main()
