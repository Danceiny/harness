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

    def crashing(self, event: str, payload=None, times: int = 1) -> list:
        original = hooks._HANDLERS[event]

        def explode(run):
            raise RuntimeError("boom")

        hooks._HANDLERS[event] = explode
        try:
            return [self.hook(event, payload) for _ in range(times)]
        finally:
            hooks._HANDLERS[event] = original

    def test_a_crash_inside_a_hook_that_guards_nothing_is_swallowed_and_shows_up_in_doctor(self):
        for event in ("session-start", "prompt", "post-tool", "pre-compact", "session-end"):
            with self.subTest(event=event):
                (result,) = self.crashing(event, {"prompt": "hello"})
                self.assertEqual((result.code, result.out, result.err), (0, "", ""))
        errors = (paths.journal_dir() / "hook-errors.jsonl").read_text(encoding="utf-8")
        self.assertIn("boom", errors)
        self.assertIn("hook error", self.run_cli("doctor").out)

    def test_a_crash_inside_the_stop_gate_holds_the_agent_then_hands_it_to_the_human(self):
        """Failing open here would turn any defect into "you may stop"; failing shut forever would be a trap."""
        sink = self.tmp / "notified.jsonl"
        config.set_value(paths.engineer_config(), "notify", "command", "cat >> %s; echo >> %s" % (sink, sink))
        results = self.crashing("stop", times=4)
        self.assertEqual([result.code for result in results], [2, 2, 2, 0])
        self.assertIn("could not check whether you may stop", results[0].err)
        self.assertIn("RuntimeError: boom", results[0].err)
        events = [json.loads(line) for line in sink.read_text(encoding="utf-8").splitlines() if line.strip()]
        self.assertEqual([event["kind"] for event in events], ["stalled"], "the human hears that the gate is broken")

    def test_a_crashing_stop_gate_does_not_hold_a_delegated_worker_or_an_unadopted_repository(self):
        (worker,) = [self.hook("stop", env={"HARNESS_DELEGATED": "1"})]
        self.assertEqual(worker.code, 0)
        elsewhere = self.tmp / "elsewhere"
        elsewhere.mkdir()
        (result,) = self.crashing("stop", {"cwd": str(elsewhere)})
        self.assertEqual((result.code, result.err), (0, ""))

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

    def test_an_approval_with_more_to_say_is_not_an_approval_and_the_human_is_told(self):
        """A yes buried in a longer message may be a quotation: it counts only as a message of its own."""
        self.hook("pre-tool", dict(FORCE_PUSH, tool_use_id="t1"), agent="codex")
        request = auth.pending(self.project_object())[0]["id"]
        said = self.hook("prompt", {"prompt": "approve %s\nand after that also rename the service" % request})
        self.assertEqual(auth.get_request(request)["state"], "pending")
        self.assertIn("counts only as a message of its own", said.out)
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
        self.new_task("Something for later", "--dod", "x")
        self.hook("prompt", {"prompt": "stop, drop this for now"})
        self.assertEqual(self.hook("stop").code, 2)
        self.ok("inbox", "triage", "M-1", "--kind", "stop")
        self.assertEqual(self.hook("stop").code, 0, "and the queue is not pushed at somebody who was told to stop")
        record = tasks.load(self.project_object(), task)
        self.assertEqual(record["state"], "paused")
        self.assertEqual((record["hold"]["by"], record["hold"]["from"]), ("human", "M-1"))

    # --- putting a task down --------------------------------------------------------------------

    def test_an_agent_cannot_put_the_task_down_by_itself(self):
        """Pausing, cancelling or switching away used to be a free way out of the gate."""
        task = self.new_task("Add retry", "--dod", "Retries proven")
        other = self.new_task("Something else", "--dod", "x")
        for command in (("task", "pause", "--why", "will come back to it"),
                        ("task", "cancel", task, "--why", "no longer needed"), ("task", "focus", other)):
            with self.subTest(command=command):
                refused = self.run_cli(*command)
                self.assertEqual(refused.code, 1, refused)
                self.assertIn("--from", refused.err)
                self.assertIn("harness task block", refused.err)
        self.assertEqual(tasks.load(self.project_object(), task)["state"], "active")
        self.assertEqual(self.hook("stop").code, 2)

    def test_the_humans_message_is_the_word_that_puts_a_task_down(self):
        task = self.new_task("Add retry", "--dod", "Retries proven")
        sink = self.tmp / "notified.jsonl"
        config.set_value(paths.engineer_config(), "notify", "command", "cat >> %s; echo >> %s" % (sink, sink))
        self.hook("prompt", {"prompt": "leave the retry work, the vendor changed their mind"})
        paused = self.run_cli("task", "pause", "--why", "the vendor changed their mind", "--from", "M-1")
        self.assertEqual(paused.code, 0, paused)
        record = tasks.load(self.project_object(), task)
        self.assertEqual((record["state"], record["hold"]["from"]), ("paused", "M-1"))
        events = [json.loads(line) for line in sink.read_text(encoding="utf-8").splitlines() if line.strip()]
        self.assertEqual([event["kind"] for event in events], ["parked"])
        self.assertIn("leave the retry work", events[0]["body"], "the human sees what was read as their word")
        self.assertEqual(self.run_cli("task", "pause", "--why", "x", "--from", "M-9").code, 1, "no such message")

    def test_a_message_older_than_the_task_cannot_be_the_reason_it_stops(self):
        with self.at("2026-03-01T09:00:00Z"):
            self.hook("prompt", {"prompt": "stop everything"})
            self.ok("inbox", "triage", "M-1", "--kind", "other")
        with self.at("2026-03-02T09:00:00Z"):
            task = self.new_task("Add retry", "--dod", "Retries proven")
            refused = self.run_cli("task", "cancel", task, "--why", "they said stop", "--from", "M-1")
        self.assertEqual(refused.code, 1)
        self.assertIn("before", refused.err)

    def test_the_human_at_their_own_terminal_needs_to_cite_nothing(self):
        task = self.new_task("Add retry", "--dod", "Retries proven")
        self.assertEqual(self.human("task", "pause", "--why", "not this week").code, 0)
        self.assertEqual(tasks.load(self.project_object(), task)["hold"]["by"], "human")
        self.assertEqual(self.human("task", "cancel", task, "--why", "dropped").code, 0)
        self.assertEqual(self.run_cli("task", "cancel", task, "--why", "again").code, 1, "it is already cancelled")

    def test_a_cancellation_read_into_a_message_can_be_taken_back(self):
        """The human is told what was read as their word — and what the notice says to do must work."""
        task = self.new_task("Add retry", "--dod", "Retries proven")
        sink = self.tmp / "notified.jsonl"
        config.set_value(paths.engineer_config(), "notify", "command", "cat >> %s; echo >> %s" % (sink, sink))
        self.hook("prompt", {"prompt": "forget the old retry idea"})
        self.assertEqual(self.run_cli("task", "cancel", task, "--why", "the human dropped it", "--from", "M-1").code, 0)
        (event,) = [json.loads(line) for line in sink.read_text(encoding="utf-8").splitlines() if line.strip()]
        self.assertEqual(event["kind"], "parked")
        self.assertIn("harness task focus %s" % task, event["body"])
        self.assertEqual(self.run_cli("task", "focus", task).code, 1, "not the agent's to revive on its own")
        self.assertEqual(tasks.load(self.project_object(), task)["state"], "cancelled")
        self.hook("prompt", {"prompt": "no — I meant the other idea, keep the retry task"})
        self.assertEqual(self.run_cli("task", "focus", task, "--from", "M-2").code, 0)
        record = tasks.load(self.project_object(), task)
        self.assertEqual(record["state"], "active")
        self.assertIn("M-2", " | ".join(entry["what"] for entry in record["history"]))
        self.assertEqual(self.hook("stop").code, 2, "and it is held to the task again")

    def test_an_agent_may_drop_work_it_queued_for_itself(self):
        self.new_task("Add retry", "--dod", "Retries proven")
        own = self.new_task("Idea for later", "--dod", "x")
        self.assertEqual(self.run_cli("task", "cancel", own, "--why", "turned out to be unnecessary").code, 0)
        self.hook("prompt", {"prompt": "also please update the changelog"})
        asked = self.new_task("Update the changelog", "--from", "M-1", "--dod", "x")
        self.assertEqual(self.run_cli("task", "cancel", asked, "--why", "skipping it").code, 1,
                         "what the human asked for is not the agent's to drop")

    def test_other_work_is_done_and_closed_without_leaving_the_task_in_hand(self):
        main = self.new_task("Add retry", "--dod", "Retries proven")
        side = self.new_task("Fix a typo", "--dod", "x")
        self.ok("dod", "attest", "D1", "--task", side, "--evidence", "typo fixed in README, see the diff")
        self.ok("checkpoint", "--task", side, "-m", "typo fixed")
        self.commit("typo")
        self.ok("done", "--task", side, "--summary", "Typo fixed")
        self.assertEqual(tasks.focused(self.project_object())["id"], main)

    def test_unblocking_a_task_while_another_is_in_hand_queues_it(self):
        first = self.new_task("Rotate key", "--dod", "Key rotated")
        self.ok("task", "block", "--reason", "The vendor console needs a login", "--need", "the vendor login")
        second = self.new_task("Add retry", "--dod", "Retries proven")
        self.assertEqual(tasks.focused(self.project_object())["id"], second)
        out = self.ok("task", "unblock", "--task", first).out
        self.assertIn("queued behind", out)
        states = {task["id"]: task["state"] for task in tasks.all_tasks(self.project_object())}
        self.assertEqual((states[first], states[second]), ("queued", "active"))

    def test_blocking_says_whether_anybody_was_told(self):
        self.new_task("Rotate key", "--dod", "Key rotated")
        out = self.ok("task", "block", "--reason", "The vendor console needs a login", "--need", "the vendor login").out
        self.assertIn("Nobody was notified", out)
        self.human("task", "unblock")
        config.set_value(paths.engineer_config(), "notify", "command", "true")
        out = self.ok("task", "block", "--reason", "The vendor console needs a login", "--need", "the vendor login").out
        self.assertIn("The human has been told", out)

    # --- what the gate can and cannot see ----------------------------------------------------------

    def test_a_task_record_that_cannot_be_read_is_a_reason_not_an_open_door(self):
        task = self.new_task("Add retry", "--dod", "Retries proven")
        record = self.repo / ".harness" / "tasks" / task / "task.json"
        for damage in ("{not json", "[]", '{"id": "%s"}' % task):
            with self.subTest(damage=damage):
                record.write_text(damage, encoding="utf-8")
                blocked = self.hook("stop")
                self.assertEqual(blocked.code, 2, blocked)
                self.assertIn("task.json", blocked.err)
                self.assertIn("git", blocked.err)

    def test_a_project_file_that_cannot_be_read_is_a_reason_too(self):
        self.new_task("Add retry", "--dod", "Retries proven")
        (self.repo / ".harness" / "project.toml").write_text("[gates\nverify = \n", encoding="utf-8")
        blocked = self.hook("stop")
        self.assertEqual(blocked.code, 2, blocked)
        self.assertIn("project.toml", blocked.err)

    def test_another_sessions_leftover_message_does_not_hold_this_one(self):
        self.hook("prompt", {"prompt": "Can you look at the flaky login test?", "session_id": "S-other"})
        self.assertEqual(self.hook("stop", {"session_id": "S-other"}).code, 2, "the session that heard it is held")
        mine = self.hook("stop", {"session_id": "S-mine"})
        self.assertEqual(mine.code, 0, mine)
        said = self.hook("prompt", {"prompt": "hello", "session_id": "S-mine"}).out
        self.assertIn("M-1", said, "but it is shown, so it is not lost")

    # --- the queue ---------------------------------------------------------------------------------

    def finish(self, task: str) -> None:
        self.ok("checkpoint", "-m", "done the thing")
        self.ok("dod", "attest", "D1", "--evidence", "integration test passes against the sandbox")
        self.commit("work")
        self.ok("done", "--summary", "Finished %s" % task)

    def test_work_waiting_in_the_queue_is_offered_once(self):
        first = self.new_task("Add retry", "--dod", "Retries proven")
        second = self.new_task("Update the changelog", "--dod", "x")
        self.finish(first)
        nudged = self.hook("stop")
        self.assertEqual(nudged.code, 2, nudged)
        self.assertIn("waiting in the queue", nudged.err)
        self.assertIn("harness task focus %s" % second, nudged.err)
        self.assertEqual(self.hook("stop").code, 0, "offered once: the agent may know why it should stop")
        self.assertEqual(self.run_cli("task", "focus", second).code, 0, "nothing is in hand: taking the next needs no word")

    def test_the_queue_is_not_offered_when_the_engineer_switched_that_off(self):
        first = self.new_task("Add retry", "--dod", "Retries proven")
        self.new_task("Update the changelog", "--dod", "x")
        self.finish(first)
        config.set_value(paths.engineer_config(), "stop", "advance_queue", False)
        self.assertEqual(self.hook("stop").code, 0)

    def test_a_blocked_task_is_no_reason_to_idle_while_other_work_waits(self):
        self.new_task("Rotate key", "--dod", "Key rotated")
        self.new_task("Update the changelog", "--dod", "x")
        self.ok("task", "block", "--reason", "The vendor console needs a login", "--need", "the vendor login")
        nudged = self.hook("stop")
        self.assertEqual(nudged.code, 2)
        self.assertIn("waits for the human; that is no reason to idle", nudged.err)

    def test_a_task_the_human_paused_is_not_offered_again(self):
        task = self.new_task("Add retry", "--dod", "Retries proven")
        self.human("task", "pause", "--why", "not this week")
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
