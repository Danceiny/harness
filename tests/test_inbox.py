"""The human's messages: every one is logged and stays new until it is triaged."""
from __future__ import annotations

from tests import support
from harness import config, inbox, paths, util


class InboxTest(support.Sandbox):
    project = True

    def setUp(self):
        super().setUp()
        self.project = self.project_object()

    def ids(self) -> list:
        return [message["id"] for message in inbox.messages(self.project)]

    def test_messages_get_sequential_ids(self):
        self.assertEqual(inbox.add(self.project, "Please add retries", session="S1")["id"], "M-1")
        self.assertEqual(inbox.add(self.project, "Also log each attempt", session="S1")["id"], "M-2")
        self.assertEqual(self.ids(), ["M-1", "M-2"])

    def test_a_message_is_kept_with_its_time_text_session_and_source(self):
        with self.at("2026-01-01T09:00:00Z"):
            inbox.add(self.project, "  请加上重试 — and log it  \n", session="S1", source="prompt")
        message = inbox.get(self.project, "M-1")
        self.assertEqual(message["text"], "请加上重试 — and log it")
        self.assertEqual(message["at"], "2026-01-01T09:00:00Z")
        self.assertEqual((message["session"], message["source"]), ("S1", "prompt"))
        self.assertEqual(message["kind"], "")

    def test_the_log_lives_in_the_engineer_home_not_the_repository(self):
        inbox.add(self.project, "Please add retries", session="S1")
        self.assertTrue(paths.inbox_file(self.project.id).is_file())
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_a_repeat_within_five_seconds_in_the_same_session_is_dropped(self):
        with self.at("2026-01-01T09:00:00Z"):
            inbox.add(self.project, "Please add retries", session="S1")
        with self.at("2026-01-01T09:00:04Z"):
            self.assertIsNone(inbox.add(self.project, "Please add retries", session="S1"))
        self.assertEqual(self.ids(), ["M-1"])

    def test_a_repeat_five_seconds_later_is_a_new_message(self):
        with self.at("2026-01-01T09:00:00Z"):
            inbox.add(self.project, "Please add retries", session="S1")
        with self.at("2026-01-01T09:00:05Z"):
            self.assertEqual(inbox.add(self.project, "Please add retries", session="S1")["id"], "M-2")

    def test_a_repeat_from_another_session_is_a_new_message(self):
        with self.at("2026-01-01T09:00:00Z"):
            inbox.add(self.project, "Please add retries", session="S1")
            self.assertEqual(inbox.add(self.project, "Please add retries", session="S2")["id"], "M-2")

    def test_repeating_an_older_message_is_a_new_message(self):
        with self.at("2026-01-01T09:00:00Z"):
            inbox.add(self.project, "yes", session="S1")
            inbox.add(self.project, "no, wait", session="S1")
            self.assertEqual(inbox.add(self.project, "yes", session="S1")["id"], "M-3")

    def test_text_the_harness_fed_back_is_not_logged(self):
        self.assertIsNone(inbox.add(self.project, "[harness] 2 messages are not triaged yet", session="S1"))
        self.assertEqual(self.ids(), [])

    def test_the_mark_only_counts_at_the_start(self):
        added = inbox.add(self.project, "what does [harness] mean here?", session="S1")
        self.assertEqual(added["id"], "M-1")

    def test_empty_text_is_not_logged(self):
        for text in ("", "   \n\t", None):
            with self.subTest(text=text):
                self.assertIsNone(inbox.add(self.project, text, session="S1"))
        self.assertEqual(self.ids(), [])

    def test_a_long_message_is_cut_to_the_configured_limit(self):
        config.set_value(paths.engineer_config(), "inbox", "max_chars", 50)
        inbox.add(self.project, "word " * 100, session="S1")
        text = inbox.get(self.project, "M-1")["text"]
        self.assertLessEqual(len(text), 50)
        self.assertTrue(text.endswith("…"), text)

    def test_triage_records_the_kind_the_task_and_a_note(self):
        inbox.add(self.project, "Please add retries", session="S1")
        with self.at("2026-01-01T09:05:00Z"):
            inbox.triage(self.project, "M-1", "task", task="T-1", note="new work")
        message = inbox.get(self.project, "M-1")
        self.assertEqual((message["kind"], message["task"], message["note"], message["triaged_at"]),
                         ("task", "T-1", "new work", "2026-01-01T09:05:00Z"))

    def test_every_documented_kind_can_be_given(self):
        for number, kind in enumerate(inbox.KINDS, 1):
            with self.subTest(kind=kind):
                inbox.add(self.project, "message %d" % number, session="S1")
                self.assertEqual(inbox.triage(self.project, "M-%d" % number, kind)["kind"], kind)

    def test_an_unknown_kind_is_refused(self):
        inbox.add(self.project, "Please add retries", session="S1")
        with self.assertRaises(util.HarnessError):
            inbox.triage(self.project, "M-1", "chitchat")
        self.assertEqual(inbox.get(self.project, "M-1")["kind"], "")

    def test_triaging_an_unknown_message_is_refused(self):
        with self.assertRaises(util.HarnessError):
            inbox.triage(self.project, "M-9", "task")
        with self.assertRaises(util.HarnessError):
            inbox.get(self.project, "M-9")

    def test_untriaged_lists_only_messages_without_a_kind(self):
        for text in ("one", "two", "three"):
            inbox.add(self.project, text, session="S1")
        inbox.triage(self.project, "M-2", "question")
        self.assertEqual([message["id"] for message in inbox.untriaged(self.project)], ["M-1", "M-3"])

    def test_a_later_triage_replaces_the_earlier_one(self):
        inbox.add(self.project, "stop for now", session="S1")
        inbox.triage(self.project, "M-1", "other")
        inbox.triage(self.project, "M-1", "stop", note="the human paused the work")
        message = inbox.get(self.project, "M-1")
        self.assertEqual((message["kind"], message["note"]), ("stop", "the human paused the work"))
        self.assertEqual(inbox.untriaged(self.project), [])



class InboxDamageTest(support.Sandbox):
    project = True

    def test_a_damaged_line_does_not_make_two_messages_share_an_id(self):
        project = self.project_object()
        for text in ("first", "second", "third"):
            inbox.add(project, text, session="S1")
        log = paths.inbox_file(project.id) if hasattr(paths, "inbox_file") else inbox._path(project)
        lines = log.read_text(encoding="utf-8").splitlines()
        lines[1] = lines[1][:20]  # the second message is cut short, as after a crash
        log.write_text("\n".join(lines) + "\n", encoding="utf-8")
        added = inbox.add(project, "fourth", session="S1")
        self.assertEqual(added["id"], "M-4")
        self.assertEqual([message["id"] for message in inbox.messages(project)], ["M-1", "M-3", "M-4"])


if __name__ == "__main__":
    import unittest

    unittest.main()
