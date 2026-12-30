import unittest

from failure import (
    ARTIFACT_ERROR,
    IMPORT_FAILURE,
    OK,
    OTHER_FAILURE,
    TIMEOUT,
    ArmTimeout,
    ArtifactError,
    ImportFailure,
    classify_exception,
    classify_traceback,
    judge_result,
    summarize_failures,
)


class ClassifyTest(unittest.TestCase):
    def test_three_failure_categories_from_text(self):
        self.assertEqual(classify_traceback("ImportFailure: project init failed"), IMPORT_FAILURE)
        self.assertEqual(classify_traceback("TimeoutExpired: Command 'layerfs project init'"), TIMEOUT)
        self.assertEqual(classify_traceback("RuntimeError: output mismatch"), ARTIFACT_ERROR)
        self.assertEqual(classify_traceback("RuntimeError: dependency writes leaked"), ARTIFACT_ERROR)
        self.assertEqual(classify_traceback("error: no LayerFS daemon at ...", phase="prepare"), IMPORT_FAILURE)
        self.assertEqual(classify_traceback("RuntimeError: mount not confirmed"), IMPORT_FAILURE)
        self.assertEqual(classify_traceback("raise ArmTimeout"), TIMEOUT)

    def test_timeout_beats_import_wording(self):
        # "timed out" while importing is still a timeout, not an import failure.
        self.assertEqual(classify_traceback("ImportFailure: project init timed out"), TIMEOUT)
        self.assertEqual(classify_traceback("project init timed out", exit_code=124, timed_out=True), TIMEOUT)
        self.assertEqual(classify_traceback("Timed out importing project", exit_code=1), TIMEOUT)

    def test_exception_classes(self):
        self.assertEqual(classify_exception(ImportFailure("x")), IMPORT_FAILURE)
        self.assertEqual(classify_exception(ArtifactError("x")), ARTIFACT_ERROR)
        self.assertEqual(classify_exception(ArmTimeout("x")), TIMEOUT)
        self.assertEqual(classify_exception(TimeoutError("x")), TIMEOUT)

    def test_exit_zero_is_ok_but_result_is_judged(self):
        self.assertEqual(classify_traceback("", exit_code=0), OK)
        good = {"equivalent": True, "prep_s": 1.0, "build_s": 2.0}
        self.assertEqual(judge_result(0, False, "", good)["category"], OK)
        self.assertEqual(judge_result(0, False, "", None)["category"], ARTIFACT_ERROR)
        self.assertEqual(judge_result(0, False, "", {**good, "equivalent": False})["category"], ARTIFACT_ERROR)
        self.assertEqual(judge_result(0, False, "", {**good, "build_s": float("nan")})["category"], ARTIFACT_ERROR)
        self.assertEqual(judge_result(0, True, "", good)["category"], TIMEOUT)
        self.assertEqual(judge_result(1, False, "output mismatch", good)["category"], ARTIFACT_ERROR)

    def test_summarize_counts_each_category(self):
        rows = [
            {"pair": "git-vs-layer", "arm": "git", "category": OK},
            {"pair": "git-vs-layer", "arm": "layer", "category": IMPORT_FAILURE},
            {"pair": "git-vs-layer", "arm": "layer", "category": TIMEOUT},
            {"pair": "git-vs-layer", "arm": "git", "category": ARTIFACT_ERROR},
            {"pair": "git-vs-layer", "arm": "git", "category": OTHER_FAILURE},
        ]
        summary = summarize_failures(rows)
        self.assertEqual(summary["total"], 5)
        self.assertEqual(summary["counts"][OK], 1)
        self.assertEqual(summary["counts"][IMPORT_FAILURE], 1)
        self.assertEqual(summary["counts"][TIMEOUT], 1)
        self.assertEqual(summary["counts"][ARTIFACT_ERROR], 1)
        self.assertEqual(summary["counts"][OTHER_FAILURE], 1)
        self.assertEqual(summary["failures_total"], 4)
        self.assertAlmostEqual(summary["success_rate"], 0.2)

    def test_unknown_category_counts_as_other_not_success(self):
        summary = summarize_failures([{"pair": "p", "arm": "a", "category": "weird"}])
        self.assertEqual(summary["counts"][OK], 0)
        self.assertEqual(summary["counts"][OTHER_FAILURE], 1)


if __name__ == "__main__":
    unittest.main()
