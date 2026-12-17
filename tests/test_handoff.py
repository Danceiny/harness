"""The per-task handoff: a managed block harness rewrites, and the rest belongs to people."""
from __future__ import annotations

from tests import support
from harness import handoff, tasks


class HandoffTest(support.Sandbox):
    project = True

    def setUp(self):
        super().setUp()
        self.project = self.project_object()
        with self.at("2026-03-01T09:00:00Z"):
            self.task = tasks.create(self.project, "Add retry", goal="Payments survive a flaky gateway")
        self.path = handoff.path_for(self.project, self.task)

    def text(self) -> str:
        return self.path.read_text(encoding="utf-8")

    def edit(self, old: str, new: str) -> None:
        text = self.text()
        self.assertIn(old, text)
        self.path.write_text(text.replace(old, new, 1), encoding="utf-8")

    def write_section(self, heading: str, body: str) -> None:
        placeholder = dict(handoff.SECTIONS)[heading]
        self.edit(heading + "\n" + placeholder, heading + "\n" + body)

    def problems(self) -> list:
        return handoff.check(self.project, self.task)

    def split(self, data: bytes):
        begin, end = handoff.META_BEGIN.encode("utf-8"), handoff.META_END.encode("utf-8")
        head, rest = data.split(begin, 1)
        block, tail = rest.split(end, 1)
        return head, block, tail

    # --- a new handoff -------------------------------------------------------------------

    def test_a_new_handoff_has_the_title_the_managed_block_and_every_section(self):
        text = self.text()
        self.assertTrue(text.startswith("# Handoff — Add retry\n"), text[:80])
        self.assertEqual(text.count(handoff.META_BEGIN), 1)
        self.assertEqual(text.count(handoff.META_END), 1)
        self.assertLess(text.index(handoff.META_BEGIN), text.index(handoff.META_END))
        tail = text.split(handoff.META_END, 1)[1]
        for heading, placeholder in handoff.SECTIONS:
            self.assertIn(heading + "\n" + placeholder, tail)
        self.assertIn(handoff.LOG_HEADING + "\n- 2026-03-01T09:00:00Z created", tail)

    def test_the_managed_block_carries_the_task_record(self):
        block = self.split(self.path.read_bytes())[1].decode("utf-8")
        self.assertIn("| Task | `%s` |" % self.task["id"], block)
        self.assertIn("| State | active · P1 |", block)
        self.assertIn("**Goal** — Payments survive a flaky gateway", block)
        self.assertIn("**Definition of Done**", block)

    # --- refresh ---------------------------------------------------------------------------

    def test_refresh_rewrites_only_the_managed_block_and_keeps_human_text_byte_for_byte(self):
        self.write_section("## Current state", "Retries work for **POST /pay**; refunds untested.  \n\tIndented line ✓")
        self.write_section("## Decisions", "Jitter — 中文说明 — because thundering herds.\n\n\nTrailing blank lines kept.")
        self.edit("# Handoff — Add retry", "# Handoff — Add retry (renamed by a person)")
        before = self.split(self.path.read_bytes())
        self.task["summary"] = "Retries are live"
        self.task["state"] = "blocked"
        self.task["blocked"] = {"reason": "gateway sandbox down", "need": "a working sandbox"}
        handoff.refresh(self.project, self.task)
        after = self.split(self.path.read_bytes())
        self.assertEqual(after[0], before[0])
        self.assertEqual(after[2], before[2])
        self.assertNotEqual(after[1], before[1])
        block = after[1].decode("utf-8")
        self.assertIn("**Conclusion** — Retries are live", block)
        self.assertIn("**Blocked** — gateway sandbox down · needs: a working sandbox", block)

    def test_refresh_keeps_the_line_endings_a_person_saved(self):
        # A handoff checked out from a CRLF commit, or saved by an editor that keeps CRLF.
        data = self.path.read_bytes().replace(b"\n", b"\r\n")
        self.path.write_bytes(data)
        before = self.split(data)
        self.task["summary"] = "Retries are live"
        handoff.refresh(self.project, self.task)
        after = self.split(self.path.read_bytes())
        self.assertEqual(after[0], before[0])
        self.assertEqual(after[2], before[2])

    def test_refresh_writes_backslashes_and_group_references_literally(self):
        self.task["summary"] = r"Paths like C:\new\table and \1 or \g<0> stay as typed"
        handoff.refresh(self.project, self.task)
        self.assertIn(r"**Conclusion** — Paths like C:\new\table and \1 or \g<0> stay as typed", self.text())

    def test_refresh_of_an_unchanged_task_leaves_the_file_alone(self):
        before = self.path.read_bytes()
        handoff.refresh(self.project, self.task)
        self.assertEqual(self.path.read_bytes(), before)

    def test_refresh_puts_a_deleted_managed_block_back_under_the_title(self):
        text = self.text()
        head, rest = text.split(handoff.META_BEGIN, 1)
        tail = rest.split(handoff.META_END, 1)[1]
        self.path.write_text(head + tail, encoding="utf-8")
        handoff.refresh(self.project, self.task)
        lines = self.text().split("\n")
        self.assertEqual(lines[0], "# Handoff — Add retry")
        self.assertEqual(lines[2], handoff.META_BEGIN)
        for heading, _placeholder in handoff.SECTIONS:
            self.assertEqual(self.text().count(heading), 1)

    def test_refresh_creates_a_missing_handoff(self):
        self.path.unlink()
        handoff.refresh(self.project, self.task)
        self.assertIn(handoff.META_BEGIN, self.text())

    # --- checkpoint -------------------------------------------------------------------------

    def test_checkpoint_appends_a_dated_line_to_the_log(self):
        with self.at("2026-03-01T10:00:00Z"):
            handoff.checkpoint(self.project, self.task, "Plan:\n  three   attempts\twith jitter")
        with self.at("2026-03-01T11:30:00Z"):
            handoff.checkpoint(self.project, self.task, "Attempts in; refunds next")
        self.assertEqual(handoff.log_entries(self.text()), [
            "- 2026-03-01T09:00:00Z created",
            "- 2026-03-01T10:00:00Z Plan: three attempts with jitter",
            "- 2026-03-01T11:30:00Z Attempts in; refunds next",
        ])
        self.assertTrue(self.text().endswith("- 2026-03-01T11:30:00Z Attempts in; refunds next\n"))

    def test_checkpoint_keeps_what_people_wrote(self):
        self.write_section("## Next steps", "1. Wire refunds\n2. Load test")
        with self.at("2026-03-01T10:00:00Z"):
            handoff.checkpoint(self.project, self.task, "refunds wired")
        self.assertIn("## Next steps\n1. Wire refunds\n2. Load test\n", self.text())

    def test_checkpoint_brings_back_a_removed_log_heading(self):
        text = self.text()
        self.path.write_text(text[:text.index(handoff.LOG_HEADING)], encoding="utf-8")
        with self.at("2026-03-01T10:00:00Z"):
            handoff.checkpoint(self.project, self.task, "log restored")
        self.assertEqual(handoff.log_entries(self.text()), ["- 2026-03-01T10:00:00Z log restored"])

    # --- check ------------------------------------------------------------------------------

    def test_check_reports_an_absolute_path(self):
        self.write_section("## Current state", "Notes are in /Users/someone/notes.txt for now.")
        problems = [p for p in self.problems() if "absolute path" in p]
        self.assertEqual(len(problems), 1, self.problems())
        self.assertIn("/Users/someone/notes.txt", problems[0])

    def test_check_reports_the_line_of_the_file_the_path_is_on(self):
        self.write_section("## Current state", "Notes are in /Users/someone/notes.txt for now.")
        number = self.text().split("\n").index("Notes are in /Users/someone/notes.txt for now.") + 1
        problems = [p for p in self.problems() if "absolute path" in p]
        self.assertEqual(len(problems), 1, self.problems())
        self.assertTrue(problems[0].startswith("line %d: " % number), (number, problems[0]))

    def test_check_reports_every_kind_of_machine_specific_path(self):
        for reference in ("/home/ada/work/x.py", "~/notes.md", "C:\\Users\\ada\\x.txt", "file:///etc/hosts",
                          "/tmp/scratch/out.log", "/Volumes/Disk/data"):
            with self.subTest(reference=reference):
                self.write_section("## References", "See %s here." % reference)
                problems = [p for p in self.problems() if "absolute path" in p]
                self.assertEqual(len(problems), 1, self.problems())
                self.path.unlink()
                handoff.refresh(self.project, self.task)

    def test_check_reports_the_workspace_path_itself(self):
        self.write_section("## References", "Edited %s/src/app.py" % self.project.root.resolve())
        problems = [p for p in self.problems() if "absolute path" in p]
        self.assertEqual(len(problems), 1, self.problems())

    def test_check_ignores_paths_inside_code_fences(self):
        self.write_section("## Current state", "Output:\n```\nwrote /Users/ada/build/out.log\n```\n"
                                               "~~~\nC:\\Users\\ada\\trace.txt\n~~~\nAll clean.")
        self.assertEqual([p for p in self.problems() if "absolute path" in p], [])

    def test_check_reports_a_relative_link_to_a_missing_file(self):
        self.write_section("## References", "See [the design](docs/design.md).")
        self.assertIn("link target docs/design.md does not exist in the workspace",
                      " | ".join(self.problems()))

    def test_check_accepts_existing_links_urls_and_anchors(self):
        self.write("docs/design.md", "# Design\n")
        self.write("src/app.py", "print('hi')\n")
        self.write_section("## References", "\n".join([
            "- [design](docs/design.md) and [its section](docs/design.md#retries)",
            "- [line](src/app.py:12) and [range](src/app.py:3:9)",
            "- [site](https://example.com/x) [mail](mailto:ada@example.com) [up](#current-state)",
        ]))
        self.assertEqual([p for p in self.problems() if "link target" in p], [])

    def test_a_fresh_handoff_reports_nothing_recorded_since_creation(self):
        problems = self.problems()
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("nothing recorded since creation", problems[0])

    def test_a_checkpoint_counts_as_something_recorded(self):
        with self.at("2026-03-01T10:00:00Z"):
            handoff.checkpoint(self.project, self.task, "plan written")
        self.assertEqual(self.problems(), [])

    def test_writing_a_section_counts_as_something_recorded(self):
        self.write_section("## Decisions", "Retry three times — the gateway recovers within seconds.")
        self.assertEqual(self.problems(), [])

    def test_a_missing_handoff_is_reported(self):
        self.path.unlink()
        problems = self.problems()
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("HANDOFF.md is missing", problems[0])


if __name__ == "__main__":
    import unittest

    unittest.main()
