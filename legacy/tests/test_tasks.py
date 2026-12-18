"""Tasks and their Definition of Done: done is something the machine checked, not something said."""
from __future__ import annotations

import json

from harness import config, evidence, handoff, paths, tasks
from tests import support


class TaskRecordTest(support.Sandbox):
    project = True

    def task(self, task_id: str) -> dict:
        return tasks.load(self.project_object(), task_id)

    def test_an_id_reads_like_the_title(self):
        with self.at("2026-03-01T09:00:00Z"):
            first = self.new_task("Add retry to the payment client")
            second = self.new_task("Add retry to the payment client")
            chinese = self.new_task("给支付客户端加重试")
        self.assertEqual(first, "T-20260301-add-retry-to-the-payment-client")
        self.assertNotEqual(first, second, "the same title twice must not overwrite the first task")
        self.assertRegex(chinese, r"^T-20260301-[0-9a-f]{6}$")

    def test_a_new_task_is_taken_in_hand(self):
        task = self.new_task("Add retry")
        self.assertEqual(self.task(task)["state"], "active")
        self.assertEqual(tasks.focused(self.project_object())["id"], task)
        self.assertTrue((self.repo / ".harness" / "tasks" / task / "HANDOFF.md").is_file())

    def test_no_focus_queues_it_behind_the_task_in_hand(self):
        first = self.new_task("First")
        second = self.new_task("Second", "--no-focus")
        self.assertEqual(self.task(second)["state"], "queued")
        self.assertEqual(tasks.focused(self.project_object())["id"], first)

    def test_a_new_task_does_not_steal_the_agent_from_the_one_in_hand(self):
        first = self.new_task("First")
        second = self.new_task("Second")
        self.assertEqual((self.task(first)["state"], self.task(second)["state"]), ("active", "queued"))

    def test_taking_another_task_in_hand_pauses_the_first(self):
        first = self.new_task("First")
        second = self.new_task("Second")
        self.assertEqual(self.human("task", "focus", second).code, 0)
        self.assertEqual((self.task(first)["state"], self.task(second)["state"]), ("paused", "active"))
        self.assertEqual(tasks.focused(self.project_object())["id"], second)
        self.assertNotIn("hold", self.task(first), "set aside for now, not parked: the queue offers it again")

    def test_priority_is_urgent_times_important(self):
        with self.at("2026-03-01T09:00:00Z"):
            cases = {
                "P0": self.new_task("Outage", "--due", "2h", "--no-focus"),
                "P1": self.new_task("Migration", "--due", "5d", "--no-focus"),
                "P2": self.new_task("Chore due today", "--due", "2h", "--not-important", "--no-focus"),
                "P3": self.new_task("Someday", "--not-important", "--no-focus"),
                "P0 said": self.new_task("Said urgent", "--urgent", "--no-focus"),
                "P1 said": self.new_task("Said not urgent", "--due", "1h", "--not-urgent", "--no-focus"),
            }
            for expected, task in cases.items():
                with self.subTest(task=task):
                    self.assertEqual(tasks.priority(self.task(task)), expected.split()[0])

    def test_a_deadline_makes_a_task_urgent_as_it_approaches(self):
        with self.at("2026-03-01T09:00:00Z"):
            task = self.new_task("Migration", "--due", "3d")
            self.assertEqual(tasks.priority(self.task(task)), "P1")
        with self.at("2026-03-03T12:00:00Z"):
            self.assertEqual(tasks.priority(self.task(task)), "P0")

    def test_the_board_orders_by_priority_then_deadline(self):
        with self.at("2026-03-01T09:00:00Z"):
            self.new_task("Someday", "--not-important", "--no-focus")
            self.new_task("Migration", "--due", "5d", "--no-focus")
            self.new_task("Outage", "--due", "2h", "--no-focus")
            self.new_task("Sooner outage", "--due", "1h", "--no-focus")
            board = self.ok("board").out
        order = [board.index(title) for title in ("Sooner outage", "Outage", "Migration", "Someday")]
        self.assertEqual(order, sorted(order), board)

    def test_blocking_needs_the_fact_and_what_only_the_human_can_give(self):
        task = self.new_task("Rotate the key")
        self.assertEqual(self.run_cli("task", "block", "--reason", "no access").code, 64)
        self.ok("task", "block", "--reason", "The vendor console wants a login", "--need", "the vendor login")
        record = self.task(task)
        self.assertEqual(record["state"], "blocked")
        self.assertEqual(record["blocked"]["need"], "the vendor login")
        self.ok("task", "unblock", "--note", "login received")
        self.assertEqual(self.task(task)["state"], "active")

    def test_cancelling_and_pausing_need_a_reason(self):
        task = self.new_task("Spike")
        self.assertEqual(self.run_cli("task", "cancel", task).code, 64)
        self.assertEqual(self.run_cli("task", "pause").code, 64)
        self.assertEqual(self.human("task", "cancel", task, "--why", "superseded by the vendor fix").code, 0)
        self.assertEqual(self.task(task)["state"], "cancelled")
        self.assertIsNone(tasks.focused(self.project_object()))

    def test_every_change_to_scope_or_deadline_is_written_down(self):
        task = self.new_task("Add retry", "--due", "3h", "--dod", "Retries proven")
        self.ok("task", "due", "2d")
        self.ok("dod", "add", "Metrics emitted")
        self.ok("dod", "rm", "D1", "--why", "covered by D2")
        history = " | ".join(entry["what"] for entry in self.task(task)["history"])
        for expected in ("deadline set to", "D2", "D1", "covered by D2"):
            self.assertIn(expected, history)

    def test_a_task_remembers_the_message_it_came_from(self):
        self.hook("prompt", {"prompt": "Please add a retry to the payment client"})
        task = self.new_task("Add retry", "--from", "M-1")
        self.assertEqual(self.task(task)["origin"], ["M-1"])
        message = json.loads((self.home / "inbox" / "demo.jsonl").read_text(encoding="utf-8").splitlines()[-1])
        self.assertEqual((message["kind"], message["task"]), ("task", task))

    def test_a_task_in_another_checkout_cannot_be_mistaken_for_one_here(self):
        self.assertEqual(self.run_cli("task", "show", "T-20200101-nope").code, 1)


class DefinitionOfDoneTest(support.Sandbox):
    project = True

    def verdicts(self) -> dict:
        result = self.run_cli("dod", "check", "--json")
        return {item["id"]: item for item in json.loads(result.out)["results"]}

    def test_a_task_without_acceptance_of_its_own_cannot_close(self):
        self.new_task("Vague work")
        verdicts = self.verdicts()
        self.assertEqual(verdicts["acceptance"]["status"], "fail")
        self.assertIn("harness dod add", verdicts["acceptance"]["detail"])

    def test_a_check_item_is_decided_by_its_command(self):
        self.new_task("Add retry", "--check", "Retry file exists :: test -f retry.txt")
        failed = self.verdicts()["D1"]
        self.assertEqual(failed["status"], "fail")
        self.assertIn("exit 1", failed["detail"])
        self.write("retry.txt", "x\n")
        passed = self.verdicts()["D1"]
        self.assertEqual(passed["status"], "pass")
        self.assertTrue(passed["evidence"].startswith("E-"))

    def test_a_failing_check_shows_the_end_of_its_output(self):
        self.new_task("Add retry", "--check", "Suite :: sh -c 'echo 12 passed; echo FAILED test_retry_backoff; exit 1'")
        result = self.run_cli("dod", "check")
        self.assertEqual(result.code, 2)
        self.assertIn("FAILED test_retry_backoff", result.out)

    def test_an_item_without_a_command_needs_an_attestation_with_evidence(self):
        self.new_task("Add retry", "--dod", "Idempotency reviewed")
        self.assertEqual(self.verdicts()["D1"]["status"], "fail")
        self.assertEqual(self.run_cli("dod", "attest", "D1").code, 64, "an attestation without evidence is a claim")
        self.ok("dod", "attest", "D1", "--evidence", "client sends an idempotency key; see payment_client.py")
        self.assertEqual(self.verdicts()["D1"]["status"], "pass")

    def test_an_item_with_a_command_cannot_be_attested_away(self):
        self.new_task("Add retry", "--check", "Suite passes :: false")
        refused = self.run_cli("dod", "attest", "D1", "--evidence", "trust me")
        self.assertEqual(refused.code, 1)
        self.assertEqual(self.verdicts()["D1"]["status"], "fail")

    def test_a_waiver_is_visible_and_needs_a_reason(self):
        task = self.new_task("Add retry", "--check", "Load test :: false", "--dod", "Reviewed")
        self.assertEqual(self.run_cli("dod", "waive", "D1").code, 64)
        self.ok("dod", "waive", "D1", "--why", "no load rig this week; owner accepted on 03-01")
        verdict = self.verdicts()["D1"]
        self.assertEqual(verdict["status"], "waived")
        self.assertIn("no load rig", verdict["detail"])
        self.assertIn("waived", self.ok("dod", "list").out)
        self.assertIn("waive", " ".join(entry["what"] for entry in tasks.load(self.project_object(), task)["history"]))

    def test_a_passed_command_is_not_run_again_on_the_same_tree(self):
        counter = self.tmp / "runs"
        self.new_task("Add retry", "--check", "Counted :: sh -c 'echo run >> %s'" % counter)
        self.verdicts()
        self.verdicts()
        self.assertEqual(counter.read_text(encoding="utf-8").count("run"), 1, "over-verification is waste")
        self.write("app.txt", "changed\n")
        self.verdicts()
        self.assertEqual(counter.read_text(encoding="utf-8").count("run"), 2, "a changed tree must be proven again")

    def test_task_bookkeeping_does_not_invalidate_a_proof(self):
        counter = self.tmp / "runs"
        self.new_task("Add retry", "--check", "Counted :: sh -c 'echo run >> %s'" % counter)
        self.verdicts()
        self.ok("checkpoint", "-m", "wrote the plan")
        self.ok("dod", "add", "Reviewed")
        self.verdicts()
        self.assertEqual(counter.read_text(encoding="utf-8").count("run"), 1)

    def test_a_failure_is_never_cached(self):
        counter = self.tmp / "runs"
        self.new_task("Add retry", "--check", "Counted :: sh -c 'echo run >> %s; exit 1'" % counter)
        self.verdicts()
        self.verdicts()
        self.assertEqual(counter.read_text(encoding="utf-8").count("run"), 2)

    def test_no_run_reports_without_executing_anything(self):
        counter = self.tmp / "runs"
        self.new_task("Add retry", "--check", "Counted :: sh -c 'echo run >> %s'" % counter)
        result = self.run_cli("dod", "check", "--no-run")
        self.assertEqual(result.code, 2)
        self.assertFalse(counter.exists())
        self.assertIn("not run on this tree yet", result.out)

    def test_a_project_item_applies_only_when_matching_files_changed(self):
        with open(str(self.repo / ".harness" / "project.toml"), "a", encoding="utf-8") as handle:
            handle.write('\n[[dod.item]]\nid = "api-docs"\ntext = "API docs regenerated"\nrun = "test -f docs/api.md"\n'
                         'when = ["api/**"]\n')
        self.commit("add a project gate")
        self.new_task("Unrelated", "--dod", "x")
        self.assertEqual(self.verdicts()["api-docs"]["status"], "skip")
        self.write("api/orders.py", "x = 1\n")
        self.assertEqual(self.verdicts()["api-docs"]["status"], "fail")
        self.write("docs/api.md", "# API\n")
        self.assertEqual(self.verdicts()["api-docs"]["status"], "pass")

    def test_a_project_item_still_applies_after_the_work_is_pushed_to_the_default_branch(self):
        """Trunk-based work: once pushed, nothing separates HEAD from origin/main — the task must still know."""
        with open(str(self.repo / ".harness" / "project.toml"), "a", encoding="utf-8") as handle:
            handle.write('\n[[dod.item]]\nid = "api-docs"\ntext = "API docs regenerated"\nrun = "test -f docs/api.md"\n'
                         'when = ["api/**"]\n')
        self.commit("add a project gate")
        self.new_task("Change the orders API", "--dod", "x")
        self.write("api/orders.py", "x = 1\n")
        self.commit("change the orders API")  # committed and pushed on main
        self.assertEqual(self.git("rev-parse", "HEAD"), self.git("rev-parse", "origin/main"))
        self.assertEqual(self.verdicts()["api-docs"]["status"], "fail")

    def test_a_task_whose_starting_commit_is_gone_falls_back_to_the_branch(self):
        with open(str(self.repo / ".harness" / "project.toml"), "a", encoding="utf-8") as handle:
            handle.write('\n[[dod.item]]\nid = "api-docs"\ntext = "API docs regenerated"\nrun = "test -f docs/api.md"\n'
                         'when = ["api/**"]\n')
        self.commit("add a project gate")
        task_id = self.new_task("Unrelated", "--dod", "x")
        project = self.project_object()
        task = tasks.load(project, task_id)
        task["base"] = "0" * 40
        tasks.save(project, task)
        self.assertEqual(self.verdicts()["api-docs"]["status"], "skip")
        self.write("api/orders.py", "x = 1\n")
        self.assertEqual(self.verdicts()["api-docs"]["status"], "fail")

    def test_a_project_can_drop_a_generic_item_it_does_not_want(self):
        with open(str(self.repo / ".harness" / "project.toml"), "a", encoding="utf-8") as handle:
            handle.write('\n[dod]\ndisable = ["pushed"]\n')
        self.new_task("Local only", "--dod", "x")
        self.assertNotIn("pushed", self.verdicts())

    def test_uncommitted_work_and_unpushed_commits_are_not_done(self):
        self.new_task("Add retry", "--dod", "x")
        self.write("retry.py", "x = 1\n")
        verdicts = self.verdicts()
        self.assertEqual(verdicts["committed"]["status"], "fail")
        self.assertIn("retry.py", verdicts["committed"]["detail"])
        self.commit("add retry", push=False)
        verdicts = self.verdicts()
        self.assertEqual((verdicts["committed"]["status"], verdicts["pushed"]["status"]), ("pass", "fail"))
        self.git("push", "-q")
        self.assertEqual(self.verdicts()["pushed"]["status"], "pass")

    def test_bookkeeping_changed_after_the_last_commit_is_not_stray_work(self):
        """The record and the handoff are committed by `done` itself, however git lists them."""
        self.new_task("Add retry", "--dod", "x")
        self.commit("the task record")
        self.ok("checkpoint", "-m", "a note written after the commit")  # ' M .harness/...' is the first status line
        self.assertEqual(self.verdicts()["committed"]["status"], "pass")

    def test_a_renamed_or_oddly_named_file_is_named_as_it_is(self):
        self.new_task("Rename", "--dod", "x")
        self.git("mv", "app.txt", "application.txt")
        self.write("notes with spaces.md", "x\n")
        self.write("数据.txt", "x\n")
        detail = self.verdicts()["committed"]["detail"]
        for expected in ("application.txt", "notes with spaces.md", "数据.txt"):
            self.assertIn(expected, detail)
        self.assertNotIn("->", detail)

    def test_a_pending_approval_for_the_task_keeps_it_open(self):
        self.new_task("Release", "--dod", "x")
        self.run_cli("auth", "request", "publish", "--what", "Publish 1.2.0 to the registry")
        verdict = self.verdicts()["approvals"]
        self.assertEqual(verdict["status"], "fail")
        self.assertIn("R-", verdict["detail"])


class ClosingTest(support.Sandbox):
    project = True

    def ready_task(self) -> str:
        task = self.new_task("Add retry", "--due", "3h", "--dod", "Retries proven")
        self.ok("checkpoint", "-m", "three attempts with jitter; proven by the integration test")
        self.ok("dod", "attest", "D1", "--evidence", "integration test in tests/test_retry.py")
        self.write("retry.py", "x = 1\n")
        self.commit("add retry")
        return task

    def test_done_records_the_commit_and_the_verdicts(self):
        task = self.ready_task()
        head = self.git("rev-parse", "HEAD")
        out = self.ok("done", "--summary", "Payment client retries three times").out
        record = tasks.load(self.project_object(), task)
        self.assertEqual(record["state"], "done")
        self.assertEqual(record["result"]["head"], head)
        self.assertEqual(record["summary"], "Payment client retries three times")
        self.assertEqual({item["status"] for item in record["result"]["items"]}, {"pass"})
        self.assertIn("DONE %s @%s" % (task, head[:12]), out)
        text = handoff.path_for(self.project_object(), record).read_text(encoding="utf-8")
        self.assertIn("**Closed**", text)

    def test_the_human_is_told_when_a_task_closes(self):
        sink = self.tmp / "notified.jsonl"
        config.set_value(paths.engineer_config(), "notify", "command", "cat >> %s; echo >> %s" % (sink, sink))
        task = self.ready_task()
        head = self.git("rev-parse", "HEAD")
        self.ok("done", "--summary", "Payment client retries three times")
        events = [json.loads(line) for line in sink.read_text(encoding="utf-8").splitlines() if line.strip()]
        done = [event for event in events if event["kind"] == "done"]
        self.assertEqual(len(done), 1)
        self.assertEqual((done[0]["task"], done[0]["project"], done[0]["urgent"]), (task, "demo", False))
        self.assertIn("Payment client retries three times", done[0]["body"])
        self.assertIn(head[:12], done[0]["body"])

    def test_done_refuses_and_changes_nothing_when_an_item_is_open(self):
        task = self.new_task("Add retry", "--dod", "Retries proven")
        before = self.git("rev-parse", "HEAD")
        result = self.run_cli("done", "--summary", "it works, trust me")
        self.assertEqual(result.code, 2)
        self.assertEqual(tasks.load(self.project_object(), task)["state"], "active")
        self.assertEqual(self.git("rev-parse", "HEAD"), before)

    def test_the_project_gate_decides(self):
        task = self.ready_task()
        self.git("rm", "-q", "app.txt")  # the gate is `test -f app.txt`
        self.commit("break the build")
        result = self.run_cli("done", "--summary", "Payment client retries three times")
        self.assertEqual(result.code, 2)
        self.assertIn("FAIL  verify", result.out)
        self.assertEqual(tasks.load(self.project_object(), task)["state"], "active")

    def test_the_task_record_is_committed_and_pushed_with_the_close(self):
        task = self.ready_task()
        self.ok("done", "--summary", "Retries in")
        self.assertEqual(self.git("status", "--porcelain"), "")
        self.assertEqual(self.git("rev-parse", "HEAD"), self.git("rev-parse", "origin/main"))
        committed = self.git("show", "--stat", "--format=%s", "HEAD")
        self.assertIn("close %s" % task, committed)
        self.assertIn(".harness/tasks/%s/task.json" % task, committed)
        self.assertNotIn("retry.py", committed, "the closing commit carries the record, never code")

    def test_no_sync_leaves_the_record_for_the_caller_to_commit(self):
        self.ready_task()
        before = self.git("rev-parse", "HEAD")
        self.ok("done", "--summary", "Retries in", "--no-sync")
        self.assertEqual(self.git("rev-parse", "HEAD"), before)
        self.assertIn(".harness/tasks/", self.git("status", "--porcelain"))

    def test_a_repository_that_keeps_task_state_local_is_never_committed_to(self):
        self.ok("init", "--local-state", "--force", "--verify", "true", "--id", "demo")
        self.commit("keep task state local")
        task = self.ready_task()
        before = self.git("rev-parse", "HEAD")
        self.ok("done", "--summary", "Retries in")
        self.assertEqual(self.git("rev-parse", "HEAD"), before)
        self.assertEqual(self.git("status", "--porcelain"), "")
        self.assertEqual(tasks.load(self.project_object(), task)["state"], "done")

    def test_closing_names_the_next_task(self):
        self.new_task("Second thing", "--no-focus", "--dod", "x")
        self.ready_task()
        out = self.ok("done", "--summary", "Retries in").out
        self.assertIn("Second thing", out)

    def test_every_verification_leaves_evidence_behind(self):
        task = self.ready_task()
        self.ok("done", "--summary", "Retries in")
        entries = evidence.entries(self.project_object(), task_id=task)
        self.assertTrue(entries)
        meta = evidence.load(self.project_object(), entries[0]["id"])
        self.assertEqual((meta["command"], meta["exit_code"]), ("test -f app.txt", 0))
        self.assertEqual(len(meta["head"]), 40)

    def test_a_closed_task_cannot_be_closed_or_reopened_by_accident(self):
        task = self.ready_task()
        self.ok("done", "--summary", "Retries in")
        again = self.run_cli("done", "--summary", "Closing it a second time", "--task", task)
        self.assertEqual(again.code, 1)
        self.assertIn("already done", again.err)

    def test_without_a_remote_pushed_is_skipped_not_failed(self):
        self.repo = self.tmp / "solo"
        self._build_repo("true", adopt=True, remote=False)
        task = self.new_task("Local", "--dod", "x")
        self.ok("checkpoint", "-m", "did it")
        self.ok("dod", "attest", "D1", "--evidence", "ran it")
        self.commit("work", push=False)
        self.ok("done", "--summary", "Local work finished")
        self.assertEqual(tasks.load(self.project_object(), task)["state"], "done")


class ScopeChangeTest(support.Sandbox):
    """What done means for a task can change — in the open, never quietly."""

    project = True

    def test_removing_an_item_is_kept_and_reported_at_the_close(self):
        sink = self.tmp / "notified.jsonl"
        config.set_value(paths.engineer_config(), "notify", "command", "cat >> %s; echo >> %s" % (sink, sink))
        task = self.new_task("Add retry", "--dod", "Retries proven", "--dod", "Metrics emitted")
        self.assertEqual(self.run_cli("dod", "rm", "D2").code, 64, "no reason, no removal")
        out = self.ok("dod", "rm", "D2", "--why", "the metrics moved to the observability task").out
        self.assertIn("on record", out)
        gone = tasks.load(self.project_object(), task)["removed"]
        self.assertEqual([(item["id"], item["text"]) for item in gone], [("D2", "Metrics emitted")])
        self.ok("checkpoint", "-m", "three attempts with jitter")
        self.ok("dod", "attest", "D1", "--evidence", "integration test in tests/test_retry.py")
        self.commit("work")
        closed = self.ok("done", "--summary", "Retries in").out
        self.assertIn("removed: D2 Metrics emitted — the metrics moved to the observability task", closed)
        events = [json.loads(line) for line in sink.read_text(encoding="utf-8").splitlines() if line.strip()]
        (done,) = [event for event in events if event["kind"] == "done"]
        self.assertIn("Removed from the acceptance: D2 Metrics emitted", done["body"])

    def test_a_generic_item_cannot_be_removed_or_waived_for_one_task(self):
        self.new_task("Add retry", "--dod", "Retries proven")
        for command in (("dod", "rm", "verify", "--why", "it is slow today"),
                        ("dod", "waive", "pushed", "--why", "will push tomorrow")):
            with self.subTest(command=command):
                refused = self.run_cli(*command)
                self.assertEqual(refused.code, 1, refused)
                self.assertIn("[dod] disable", refused.err)

    def test_a_command_written_into_a_plain_item_is_caught_not_swallowed(self):
        """`--dod "tests pass :: make test"` used to become an item nobody could ever prove."""
        refused = self.run_cli("task", "new", "Add retry", "--dod", "Tests pass :: make test")
        self.assertEqual(refused.code, 1, refused)
        self.assertIn("--check", refused.err)
        self.assertEqual(tasks.all_tasks(self.project_object()), [])
        self.assertEqual(self.run_cli("task", "new", "Add retry", "--check", "Tests pass :: true").code, 0)

    def test_a_cancelled_task_comes_back_only_on_the_humans_word(self):
        """A cancellation must be something its owner can take back — and nobody else."""
        task = self.new_task("Spike", "--dod", "x")
        self.human("task", "cancel", task, "--why", "dropped")
        refused = self.run_cli("task", "focus", task)
        self.assertEqual(refused.code, 1)
        self.assertIn("human's call", refused.err)
        self.assertEqual(tasks.load(self.project_object(), task)["state"], "cancelled")
        self.assertEqual(self.human("task", "focus", task).code, 0)
        record = tasks.load(self.project_object(), task)
        self.assertEqual(record["state"], "active")
        self.assertNotIn("closed", record)
        self.assertIn("taken up again", " | ".join(entry["what"] for entry in record["history"]))
        self.assertEqual(tasks.focused(self.project_object())["id"], task)

    def test_a_task_closed_as_done_stays_closed(self):
        task = self.new_task("Spike", "--dod", "x")
        self.ok("checkpoint", "-m", "did it")
        self.ok("dod", "attest", "D1", "--evidence", "ran it")
        self.commit("work")
        self.ok("done", "--summary", "Spike finished")
        refused = self.human("task", "focus", task)
        self.assertEqual(refused.code, 1)
        self.assertIn("new task", refused.err)

    def test_a_branch_without_an_upstream_is_told_how_to_get_one(self):
        self.new_task("Add retry", "--dod", "x")
        self.git("checkout", "-q", "-b", "topic")
        self.write("retry.py", "x = 1\n")
        self.commit("work", push=False)
        results = json.loads(self.run_cli("dod", "check", "--json").out)["results"]
        (pushed,) = [item for item in results if item["id"] == "pushed"]
        self.assertEqual(pushed["status"], "fail")
        self.assertIn("git push -u", pushed["detail"])
        self.assertIn("topic", pushed["detail"])

    def test_the_task_record_that_cannot_be_read_is_named(self):
        task = self.new_task("Add retry", "--dod", "x")
        record = self.repo / ".harness" / "tasks" / task / "task.json"
        record.write_text("{broken", encoding="utf-8")
        project = self.project_object()
        self.assertIsNone(tasks.focused(project))
        self.assertIn("task.json", tasks.focus_problem(project))
        record.write_text(json.dumps({"id": task}), encoding="utf-8")
        self.assertIn("task.json", tasks.focus_problem(project), "half a record is no record")


class VerifyAndProveTest(support.Sandbox):
    project = True

    def test_a_failing_gate_is_reported_once(self):
        self.git("rm", "-q", "app.txt")
        out = self.run_cli("verify").out
        self.assertEqual(out.count("test -f app.txt"), 1, out)

    def test_verify_returns_the_gates_exit_code_and_keeps_the_output(self):
        self.assertEqual(self.run_cli("verify").code, 0)
        self.git("rm", "-q", "app.txt")
        self.assertEqual(self.run_cli("verify").code, 2)

    def test_prove_runs_any_command_and_returns_its_exit_code(self):
        result = self.launch("prove", "--label", "probe", "--", "sh", "-c", "echo seen; exit 7")
        self.assertEqual(result.code, 7)
        self.assertIn("seen", result.out)
        entries = evidence.entries(self.project_object())
        self.assertEqual(entries[0]["label"], "probe")
        self.assertEqual(entries[0]["exit_code"], 7)


if __name__ == "__main__":
    import unittest

    unittest.main()
