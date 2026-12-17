"""Reports: the pyramid lint and the per-audience skeletons."""
from __future__ import annotations

import unittest

from tests import support
from harness import config, evidence, paths, report, tasks, util

LIMITS = {"lead_max_chars": 60, "max_chars": 300, "max_highlights": 3}


class LintTest(support.Sandbox):
    def lint(self, text: str, **kwargs) -> list:
        return report.lint(text, dict(LIMITS), **kwargs)

    def test_a_short_conclusion_with_a_key_point_passes(self):
        self.assertEqual(self.lint("Retries are live and proven by **E-1**.\n\nDetails follow."), [])

    def test_an_opening_paragraph_over_the_limit_is_reported_with_its_length(self):
        lead = "a" * 70 + " **x**"
        problems = self.lint(lead)
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("the opening paragraph is %d characters" % len(lead), problems[0])
        self.assertIn("must fit in 60", problems[0])

    def test_cjk_characters_count_double_against_the_lead(self):
        self.assertEqual(report.width("中文"), 4)
        self.assertEqual(report.width("ＡＢ"), 4)  # full-width Latin counts double too
        self.assertEqual(report.width("ab"), 2)
        ascii_lead = "a" * 32 + " **x**"  # 38 units
        cjk_lead = "重" * 32 + " **x**"   # 70 units
        self.assertEqual(self.lint(ascii_lead), [])
        problems = self.lint(cjk_lead)
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("is 70 characters", problems[0])

    def test_cjk_characters_count_double_against_the_total_budget(self):
        body = "Done. **x**\n\n"
        self.assertEqual(self.lint(body + "a" * 200), [])
        problems = self.lint(body + "试" * 200)
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("the report is %d characters; the budget is 300" % report.width(body.strip() + "\n\n" + "试" * 200),
                      problems[0])

    def test_an_opening_that_ends_with_a_colon_introduces_instead_of_concluding(self):
        for lead in ("Here is what I did:", "结果如下："):
            with self.subTest(lead=lead):
                problems = self.lint(lead + "\n\n- **one** thing")
                self.assertEqual(len(problems), 1, problems)
                self.assertIn("ends with a colon", problems[0])

    def test_headings_and_rules_before_the_conclusion_are_skipped(self):
        text = "# Report\n\n---\n\nRetries are live. **E-1** proves it.\n\n## Changes\n\nA long section."
        self.assertEqual(report.lead_of(text), "Retries are live. **E-1** proves it.")
        self.assertEqual(self.lint(text), [])

    def test_a_report_with_only_headings_has_no_opening_paragraph(self):
        problems = self.lint("# Report\n\n## Details\n\n---")
        self.assertIn("there is no opening paragraph: start with the conclusion", problems)

    def test_a_report_without_a_bold_key_point_is_reported(self):
        problems = self.lint("Retries are live.\n\nNothing else to say.")
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("no key point is marked", problems[0])
        self.assertIn("1–3", problems[0])

    def test_more_bold_key_points_than_allowed_are_reported(self):
        problems = self.lint("Done. **a** **b** __c__ __d__")
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("4 things are in bold", problems[0])
        self.assertIn("keep at most 3", problems[0])

    def test_the_most_key_points_allowed_pass(self):
        self.assertEqual(self.lint("Done. **a** **b** __c__"), [])

    def test_a_report_over_its_budget_is_reported(self):
        text = "Done. **x**\n\n" + "b" * 400
        problems = self.lint(text)
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("the report is %d characters; the budget is 300" % len(text), problems[0])

    def test_an_explicit_budget_overrides_the_configured_one(self):
        text = "Done. **x**\n\n" + "b" * 100
        self.assertEqual(self.lint(text), [])
        problems = self.lint(text, budget=50)
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("the budget is 50", problems[0])

    def test_code_fences_count_toward_neither_the_lead_the_budget_nor_the_key_points(self):
        fenced = "```\n" + "log line **not a key point**\n" * 40 + "```\n\n"
        tilde = "~~~\n" + "x" * 500 + " **a** **b** **c** **d**\n~~~\n"
        text = fenced + "Retries are live. **E-1** proves it.\n\n" + tilde
        self.assertEqual(self.lint(text), [])

    def test_an_empty_report_is_reported(self):
        self.assertEqual(self.lint(" \n\n\t"), ["the report is empty"])

    def test_the_engineer_settings_set_the_limits_when_none_are_given(self):
        text = "Retries are live and proven. **E-1**"
        self.assertEqual(report.lint(text), [])  # the defaults: lead 240, 7 highlights
        config.set_value(paths.engineer_config(), "report", "lead_max_chars", 10)
        problems = report.lint(text)
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("must fit in 10", problems[0])


class AudienceTest(support.Sandbox):
    def test_every_alias_names_a_known_audience(self):
        for alias, target in report.ALIASES.items():
            with self.subTest(alias=alias):
                self.assertIn(target, report.AUDIENCES)
                self.assertEqual(report.audience(alias), target)

    def test_every_audience_name_stands_for_itself(self):
        for name in report.AUDIENCES:
            with self.subTest(name=name):
                self.assertEqual(report.audience(name), name)

    def test_audience_names_ignore_case_and_surrounding_space(self):
        self.assertEqual(report.audience("  QA "), "quality")
        self.assertEqual(report.audience("Programmer"), "programmer")
        self.assertEqual(report.audience("PM"), "product-logic")

    def test_an_unknown_audience_is_refused_naming_the_choices(self):
        with self.assertRaises(util.HarnessError) as caught:
            report.audience("investor")
        for name in report.AUDIENCES:
            self.assertIn(name, str(caught.exception))
        with self.assertRaises(util.HarnessError):
            report.audience("")


class SkeletonTest(support.Sandbox):
    def test_every_audience_gets_a_skeleton_with_its_reader_budget_and_shape(self):
        for key, (who, need, budget, sections) in report.AUDIENCES.items():
            with self.subTest(audience=key):
                text = report.skeleton(key)
                lines = text.splitlines()
                self.assertEqual(lines[0], "# Report for: %s — %s" % (key, who))
                self.assertIn("They need %s." % need, lines)
                self.assertIn("Budget: %d characters in all;" % budget, text)
                self.assertIn("## Shape", lines)
                for section in sections:
                    self.assertIn("- " + section, lines)
                self.assertEqual(lines[-1], "Check the result with `harness report lint <file>` before you send it.")
                self.assertNotIn("Facts on record", text)

    def test_every_skeleton_opens_its_shape_with_the_conclusion(self):
        for key in report.AUDIENCES:
            with self.subTest(audience=key):
                lines = report.skeleton(key).splitlines()
                first = lines[lines.index("## Shape") + 1]
                self.assertTrue(first.startswith("- **Conclusion**"), first)

    def test_an_alias_gets_the_same_skeleton_as_its_audience(self):
        self.assertEqual(report.skeleton("boss"), report.skeleton("lead"))
        self.assertEqual(report.skeleton("UX"), report.skeleton("product-design"))

    def test_the_skeleton_states_the_engineers_lead_and_highlight_limits(self):
        config.set_value(paths.engineer_config(), "report", "lead_max_chars", 120)
        config.set_value(paths.engineer_config(), "report", "max_highlights", 4)
        text = report.skeleton("programmer")
        self.assertIn("the first paragraph is the conclusion, at most 120.", text)
        self.assertIn("(at most 4)", text)

    def test_an_unknown_audience_has_no_skeleton(self):
        with self.assertRaises(util.HarnessError):
            report.skeleton("investor")


class SkeletonFactsTest(support.Sandbox):
    project = True

    def test_the_skeleton_carries_the_facts_on_record_for_the_task(self):
        project = self.project_object()
        self.write("retry.py", "attempts = 3\n")
        self.commit("add retry", push=False)  # one file changed since the pushed base
        task = tasks.create(project, "Add retry", goal="Payments survive a flaky gateway")
        task["summary"] = "Retries are live"
        proof = evidence.run_recorded(project, "echo ok", label="verify", task_id=task["id"])
        evidence.run_recorded(project, "echo unrelated", label="other", task_id="T-other")
        results = [
            {"id": "D1", "text": "Three attempts with jitter", "status": "pass", "evidence": proof["id"], "detail": ""},
            {"id": "D2", "text": "Idempotency reviewed", "status": "fail", "evidence": "",
             "detail": "exit 3 — `make idem`\nlast lines"},
        ]
        lines = report.skeleton("lead", project, task, results).splitlines()
        self.assertIn("## Facts on record (use these; do not restate from memory)", lines)
        self.assertIn("- Task: %s — Add retry [active]" % task["id"], lines)
        self.assertIn("- Goal: Payments survive a flaky gateway", lines)
        self.assertIn("- Conclusion on record: Retries are live", lines)
        self.assertIn("- DoD D1: PASS — Three attempts with jitter [%s]" % proof["id"], lines)
        self.assertIn("- DoD D2: FAIL — Idempotency reviewed — exit 3 — `make idem` last lines", lines)
        self.assertIn("- Evidence %s: exit 0, verify — `echo ok`" % proof["id"], lines)
        self.assertFalse([line for line in lines if "echo unrelated" in line], "evidence of another task leaked in")
        change = [line for line in lines if line.startswith("- Change: ")]
        self.assertEqual(len(change), 1, lines)
        self.assertIn("1 file changed", change[0])


if __name__ == "__main__":
    unittest.main()
