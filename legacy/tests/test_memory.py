"""Long memory and lessons: facts that outlive a conversation, mistakes that become checks."""
from __future__ import annotations

from tests import support
from harness import memory, paths, toml_compat, util

try:  # Python >= 3.11
    import tomllib
except ImportError:  # Python 3.9 / 3.10
    tomllib = None


class MemoryTest(support.Sandbox):
    def names(self, metas) -> list:
        return sorted(meta["name"] for meta in metas)

    def test_a_memory_is_recalled_by_its_name(self):
        memory.remember("Prefer small pull requests", kind="feedback", name="small-prs", source="review 12")
        recalled = memory.recall("small-prs")
        self.assertEqual(recalled["text"], "Prefer small pull requests")
        self.assertEqual(recalled["type"], "feedback")
        self.assertEqual(recalled["project"], memory.EVERYWHERE)
        self.assertEqual(recalled["source"], "review 12")

    def test_the_name_comes_from_the_text_when_none_is_given(self):
        saved = memory.remember("Always run make verify before done")
        self.assertEqual(saved["name"], "always-run-make-verify-before-done")
        self.assertEqual(memory.recall(saved["name"])["text"], "Always run make verify before done")

    def test_a_memory_written_in_chinese_gets_a_stable_name_and_its_text_back(self):
        saved = memory.remember("用户偏好：报告用中文，结论先行")
        self.assertRegex(saved["name"], r"^[0-9a-f]{6}$")
        self.assertEqual(memory.recall(saved["name"])["text"], "用户偏好：报告用中文，结论先行")

    def test_multi_line_text_survives_the_round_trip_through_the_file(self):
        text = ("First line: looks like front matter\n---\ntype: user\n\n  indented line\n"
                "Ünïcödé — 中文 ✓\n\n\nlast line")
        memory.remember(text, kind="reference", name="tricky", project_id="alpha")
        recalled = memory.recall("tricky")
        self.assertEqual(recalled["text"], text)
        self.assertEqual(recalled["type"], "reference")
        self.assertEqual(recalled["project"], "alpha")

    def test_remembering_the_same_name_replaces_it_and_keeps_when_it_was_first_made(self):
        with self.at("2026-01-01T00:00:00Z"):
            memory.remember("Deploys happen on Tuesdays", name="deploy-day", source="ops")
        with self.at("2026-02-01T00:00:00Z"):
            memory.remember("Deploys happen on Thursdays", name="deploy-day")
        recalled = memory.recall("deploy-day")
        self.assertEqual(recalled["text"], "Deploys happen on Thursdays")
        self.assertEqual(recalled["created"], "2026-01-01T00:00:00Z")
        self.assertEqual(recalled["updated"], "2026-02-01T00:00:00Z")
        self.assertEqual(recalled["source"], "ops")
        self.assertEqual(self.names(memory.memories()), ["deploy-day"])

    def test_forget_removes_a_memory(self):
        memory.remember("Temporary fact", name="temp")
        memory.forget("temp")
        with self.assertRaises(util.HarnessError):
            memory.recall("temp")
        with self.assertRaises(util.HarnessError):
            memory.forget("temp")

    def test_a_memory_needs_text_and_a_known_type(self):
        with self.assertRaises(util.HarnessError):
            memory.remember("   ")
        with self.assertRaises(util.HarnessError):
            memory.remember("A fact", kind="gossip")
        self.assertEqual(memory.memories(), [])

    def test_memories_are_private_files_in_the_engineer_home(self):
        saved = memory.remember("A private fact", name="private")
        self.assertEqual(saved["path"], str(paths.memory_dir() / "private.md"))
        self.assertEqual((paths.memory_dir() / "private.md").stat().st_mode & 0o777, 0o600)

    def test_project_memories_stay_in_their_project_and_everywhere_ones_show_in_all(self):
        memory.remember("Alpha uses Postgres", name="alpha-db", project_id="alpha")
        memory.remember("Beta uses MySQL", name="beta-db", project_id="beta")
        memory.remember("Write tests first", name="tests-first", project_id=memory.EVERYWHERE)
        self.assertEqual(self.names(memory.memories("alpha")), ["alpha-db", "tests-first"])
        self.assertEqual(self.names(memory.memories("beta")), ["beta-db", "tests-first"])
        self.assertEqual(self.names(memory.memories("gamma")), ["tests-first"])
        self.assertEqual(self.names(memory.memories()), ["alpha-db", "beta-db", "tests-first"])

    def test_memories_can_be_listed_by_type(self):
        memory.remember("Ada prefers terse reports", kind="user", name="terse")
        memory.remember("Do not mock the database", kind="feedback", name="no-mocks")
        self.assertEqual(self.names(memory.memories(kind="feedback")), ["no-mocks"])

    def test_a_hand_written_memory_file_is_read_with_defaults(self):
        paths.memory_dir().mkdir(parents=True, exist_ok=True)
        (paths.memory_dir() / "by-hand.md").write_text("Written without front matter.\n", encoding="utf-8")
        recalled = memory.recall("by-hand")
        self.assertEqual(recalled["text"], "Written without front matter.")
        self.assertEqual(recalled["type"], "project")
        self.assertEqual(recalled["project"], memory.EVERYWHERE)

    def test_search_ranks_by_how_often_the_words_occur(self):
        memory.remember("Retry once on timeout", name="once")
        memory.remember("Retry with jitter; retry at most three times on timeout", name="jitter")
        memory.remember("Unrelated deploy note", name="deploy")
        self.assertEqual([meta["name"] for meta in memory.search("retry timeout")], ["jitter", "once"])
        self.assertEqual(memory.search("kubernetes"), [])

    def test_search_respects_the_project_scope(self):
        memory.remember("Retry in alpha", name="alpha-retry", project_id="alpha")
        memory.remember("Retry in beta", name="beta-retry", project_id="beta")
        self.assertEqual([meta["name"] for meta in memory.search("retry", "alpha")], ["alpha-retry"])

    def test_for_brief_puts_feedback_first_then_this_projects_facts(self):
        with self.at("2026-01-01T00:00:00Z"):
            memory.remember("Reference: runbook lives in docs/", kind="reference", name="runbook")
            memory.remember("Ada is a backend engineer", kind="user", name="who")
            memory.remember("General project rule", kind="project", name="p-everywhere")
            memory.remember("Alpha project rule", kind="project", name="p-alpha", project_id="alpha")
            memory.remember("Never skip the gate", kind="feedback", name="gate")
        self.assertEqual(memory.for_brief("alpha", limit=4), [
            "Never skip the gate (gate)", "Alpha project rule (p-alpha)", "General project rule (p-everywhere)",
            "Ada is a backend engineer (who)"])

    def test_for_brief_prefers_the_newest_within_a_type(self):
        with self.at("2026-01-01T00:00:00Z"):
            memory.remember("Older feedback", kind="feedback", name="older")
        with self.at("2026-02-01T00:00:00Z"):
            memory.remember("Newer feedback", kind="feedback", name="newer")
        self.assertEqual(memory.for_brief("alpha", limit=1), ["Newer feedback (newer)"])

    def test_for_brief_stops_at_its_character_budget(self):
        for index in range(3):
            memory.remember(("fact %d " % index) + "x" * 93, name="fact-%d" % index)  # 100 characters each
        self.assertEqual(len(memory.for_brief("alpha", limit=4, max_chars=250)), 2)
        self.assertEqual(len(memory.for_brief("alpha", limit=4, max_chars=300)), 3)
        for line in memory.for_brief("alpha", limit=4, max_chars=1000):
            self.assertLessEqual(len(line.rsplit(" (", 1)[0]), 150)


class LessonTest(support.Sandbox):
    def test_a_new_lesson_gets_the_next_id_and_is_not_a_recurrence(self):
        first, recurred = memory.learn("Ran the gate on a stale tree")
        self.assertEqual((first["id"], first["count"], recurred), ("L-1", 1, False))
        second, recurred = memory.learn("Forgot to push before done")
        self.assertEqual((second["id"], recurred), ("L-2", False))

    def test_learning_again_with_same_reports_a_recurrence_and_counts_it(self):
        lesson, _ = memory.learn("Ran the gate on a stale tree", project_id="alpha")
        again, recurred = memory.learn("", same=lesson["id"])
        self.assertTrue(recurred)
        self.assertEqual((again["id"], again["count"]), ("L-1", 2))
        memory.learn("it happened once more", same=lesson["id"])
        self.assertEqual([(entry["id"], entry["count"]) for entry in memory.lessons("alpha")], [("L-1", 3)])

    def test_the_same_lesson_in_other_case_and_punctuation_is_a_recurrence(self):
        memory.learn("Run the gate before done!", project_id="alpha")
        again, recurred = memory.learn("run the gate, before DONE", project_id="alpha")
        self.assertTrue(recurred)
        self.assertEqual((again["id"], again["count"]), ("L-1", 2))

    def test_the_same_words_in_another_project_are_a_new_lesson(self):
        memory.learn("Run the gate before done", project_id="alpha")
        other, recurred = memory.learn("Run the gate before done", project_id="beta")
        self.assertFalse(recurred)
        self.assertEqual(other["id"], "L-2")

    def test_same_with_an_unknown_lesson_is_refused(self):
        with self.assertRaises(util.HarnessError):
            memory.learn("text", same="L-9")

    def test_a_lesson_needs_text(self):
        with self.assertRaises(util.HarnessError):
            memory.learn("   ")

    def test_unlearn_removes_a_lesson_and_its_id_is_never_reused(self):
        memory.learn("first")
        memory.learn("second")
        memory.unlearn("L-2")
        self.assertEqual([entry["id"] for entry in memory.lessons()], ["L-1"])
        third, _ = memory.learn("third")
        self.assertEqual(third["id"], "L-3")
        with self.assertRaises(util.HarnessError):
            memory.unlearn("L-2")

    def test_lessons_are_scoped_to_their_project(self):
        memory.learn("alpha only", project_id="alpha")
        memory.learn("everywhere")
        memory.learn("beta only", project_id="beta")
        self.assertEqual(sorted(entry["text"] for entry in memory.lessons("alpha")), ["alpha only", "everywhere"])
        self.assertEqual(len(memory.lessons()), 3)

    def test_a_recurring_lesson_is_listed_first_and_flagged_for_promotion_in_the_brief(self):
        memory.learn("once only")
        twice, _ = memory.learn("happened twice")
        memory.learn("", same=twice["id"])
        lines = memory.for_brief_lessons("alpha")
        self.assertEqual(lines[0], "happened twice — seen 2 times: promote it to a check (L-2)")
        self.assertEqual(lines[1], "once only (L-1)")


class PromotionTest(support.Sandbox):
    project = True

    def setUp(self):
        super().setUp()
        self.project = self.project_object()

    def test_promote_appends_a_dod_item_that_both_parsers_read(self):
        original = self.project.config_path.read_text(encoding="utf-8")
        lesson, _ = memory.learn('Don\'t "force-push" C:\\work\\main — 中文也行', project_id=self.project.id)
        with self.at("2026-02-03T10:00:00Z"):
            values = memory.promote(self.project, lesson["id"], "! git log -1 --format=%s | grep -q 'WIP'",
                                    when=["src/**", "api/**"])
        self.assertEqual(values["id"], "lesson-1")
        text = self.project.config_path.read_text(encoding="utf-8")
        self.assertTrue(text.startswith(original.rstrip("\n")), "the contract above was changed")
        self.assertIn("# Promoted from lesson L-1 on 2026-02-03.\n[[dod.item]]\n", text)
        expected = {"id": "lesson-1", "text": lesson["text"], "run": "! git log -1 --format=%s | grep -q 'WIP'",
                    "when": ["src/**", "api/**"]}
        parsed = toml_compat._MiniParser(text).parse()
        self.assertEqual(parsed["dod"]["item"], [expected])
        if tomllib is not None:
            self.assertEqual(tomllib.loads(text), parsed)
        self.assertEqual(self.project.config["dod"]["item"], [expected])

    def test_a_promoted_lesson_cannot_be_promoted_twice_and_leaves_the_brief(self):
        lesson, _ = memory.learn("Pushed without running the gate", project_id=self.project.id)
        memory.promote(self.project, lesson["id"], "make verify", item_id="gate-first")
        self.assertEqual(memory.lessons(self.project.id)[0]["promoted"], "gate-first")
        self.assertEqual(memory.for_brief_lessons(self.project.id), [])
        with self.assertRaises(util.HarnessError):
            memory.promote(self.project, lesson["id"], "make verify", item_id="again")

    def test_promotion_needs_a_check_command(self):
        lesson, _ = memory.learn("Something went wrong", project_id=self.project.id)
        with self.assertRaises(util.HarnessError):
            memory.promote(self.project, lesson["id"], "   ")

    def test_promotion_refuses_an_item_id_the_project_already_has(self):
        first, _ = memory.learn("first mistake", project_id=self.project.id)
        second, _ = memory.learn("second mistake", project_id=self.project.id)
        memory.promote(self.project, first["id"], "true", item_id="no-repeat")
        before = self.project.config_path.read_text(encoding="utf-8")
        with self.assertRaises(util.HarnessError):
            memory.promote(self.project, second["id"], "true", item_id="no-repeat")
        self.assertEqual(self.project.config_path.read_text(encoding="utf-8"), before)

    def test_promoting_an_unknown_lesson_is_refused(self):
        with self.assertRaises(util.HarnessError):
            memory.promote(self.project, "L-7", "true")



class MemorySafetyTest(support.Sandbox):
    def test_two_facts_that_begin_alike_are_both_kept(self):
        opening = "The deploy pipeline for the billing service must always be run from the release branch"
        first = memory.remember(opening + ", never from main.")
        second = memory.remember(opening + ", and only after the migration job is green.")
        self.assertNotEqual(first["name"], second["name"])
        self.assertEqual(len(memory.memories()), 2)
        self.assertEqual(memory.recall(first["name"])["text"], opening + ", never from main.")

    def test_the_same_fact_twice_is_one_memory(self):
        first = memory.remember("Run the linter before every commit")
        second = memory.remember("Run the linter before every commit")
        self.assertEqual(first["name"], second["name"])
        self.assertEqual(len(memory.memories()), 1)

    def test_a_given_name_still_replaces(self):
        memory.remember("Old wording", name="style")
        memory.remember("New wording", name="style")
        self.assertEqual([meta["text"] for meta in memory.memories()], ["New wording"])

    def test_a_line_break_in_a_field_cannot_forge_another_field(self):
        memory.remember("The fact", name="fact", kind="feedback", source="review 12\ntype: user\nproject: other")
        recalled = memory.recall("fact")
        self.assertEqual(recalled["type"], "feedback")
        self.assertEqual(recalled["project"], memory.EVERYWHERE)
        self.assertEqual(recalled["source"], "review 12 type: user project: other")
        self.assertEqual(recalled["text"], "The fact")


if __name__ == "__main__":
    import unittest

    unittest.main()
